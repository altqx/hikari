use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Focusable as _, FontWeight, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, prelude::FluentBuilder as _,
    px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::catalogue_section_of;
use hikari_shell::controls::{Button, ControlColours, LinkButton, icon_element, rgba};
use hikari_shell::{
    InlineBarParts, InlineBarSeverity, LocaleDirectionExt as _, SectionTops, SettingsPageId,
    SettingsTab, inline_bar, program_direction,
};

use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::project_pages::ProjectSection;
use crate::qt_page::{HEADING_TEXT, ROW_PAD_X, body_text_px, card_divider, line_of, section_card};
use crate::section_views::has_own_view;
use crate::sidebar::{SidebarEntryKind, parent_page_of};

pub(crate) const CONTENT_X: f32 = 24.0;
const CONTENT_TOP: f32 = 16.0;
const CONTENT_BOTTOM: f32 = 36.0;
const HEADING_TOP: f32 = 8.0;
const PAGE_GAP: f32 = 28.0;
const ROW_GAP: f32 = 14.0;
pub(crate) const SECTION_TOP: f32 = 8.0;
const FOLLOW_SLACK: f32 = 8.0;
const SHORTCUTS_ROOM_BELOW: f32 = 96.0;
const NEAR: f32 = 120.0;
const FIRST_VIEW: f32 = 600.0;
const GUESSED_ROW: f32 = 44.0;
const GUESSED_TITLE: f32 = 30.0;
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
    pub(crate) handle: ScrollHandle,
    drawn: Vec<Drawn>,
    followed: Pixels,
    target: Option<Anchor>,
    landed: bool,
    moved_to: Option<Pixels>,
    pub(crate) row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drawing: Option<Anchor>,
    rows: HashMap<String, Anchor>,
    section_tops: SectionTops,
}

/// One child of the column in the last frame; `whole` is false for the empty box of a far one.
struct Drawn {
    anchor: Option<Anchor>,
    name: String,
    expected: Option<Pixels>,
    whole: bool,
}

pub(crate) enum Content {
    FileProblem,
    LandingNote,
    Text(String),
    Heading { title: SharedString },
    Page(SettingsPageId),
    Shortcuts,
    Section(usize, &'static str, Vec<VisibleSettingRow>),
    Project(usize, ProjectSection),
    ShortcutResults,
}

pub(crate) struct Item {
    anchor: Option<Anchor>,
    name: String,
    margin: f32,
    guess: f32,
    content: Content,
}

impl Item {
    pub(crate) fn heading(page: &str, title: SharedString, first: bool) -> Self {
        let gap = if first { 0.0 } else { PAGE_GAP - ROW_GAP };
        Self {
            anchor: Some(Anchor::Page(page.to_owned())),
            name: format!("page {page}"),
            margin: gap + HEADING_TOP,
            guess: GUESSED_TITLE,
            content: Content::Heading { title },
        }
    }

    pub(crate) fn section(id: &str, index: usize, rows: usize, content: Content) -> Self {
        let kind = matches!(content, Content::Project(..));
        Self {
            anchor: Some(Anchor::Section(id.to_owned())),
            name: format!("section {id} {rows} {kind}"),
            margin: if index > 0 { SECTION_TOP } else { 0.0 },
            guess: GUESSED_TITLE + GUESSED_ROW * rows as f32,
            content,
        }
    }

    pub(crate) fn page(id: SettingsPageId) -> Self {
        Self::plain(view_name(id.as_str()), Content::Page(id))
    }

    fn plain(name: impl Into<String>, content: Content) -> Self {
        Self {
            anchor: None,
            name: name.into(),
            margin: 0.0,
            guess: GUESSED_ROW,
            content,
        }
    }
}

/// How high each part of the column was when it was last drawn, kept while the program runs so
/// the next Settings window only draws the parts near the view.
#[derive(Default)]
struct KnownHeights {
    drawn_with: Option<(Pixels, String)>,
    width: Pixels,
    of: HashMap<String, Pixels>,
}

impl Global for KnownHeights {}

struct Place {
    top: Pixels,
    height: Pixels,
    known: bool,
}

impl ColumnScroll {
    pub(crate) fn new(section_tops: SectionTops) -> Self {
        Self {
            section_tops,
            ..Self::default()
        }
    }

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

    /// The height this frame is drawn for: the last one, or a guess before there is one.
    fn view_height(&self) -> Pixels {
        match self.handle.bounds().size.height {
            unknown if unknown == px(0.0) => px(FIRST_VIEW),
            height => height,
        }
    }

    fn top_of(&self, anchor: &Anchor) -> Option<Pixels> {
        let index = self
            .drawn
            .iter()
            .position(|drawn| drawn.anchor.as_ref() == Some(anchor))?;
        let item = self.handle.bounds_for_item(index)?;
        Some(item.top() - self.handle.bounds().top() - px(room_above(anchor)))
    }

    fn top_in_registered_page(&self, section: &str) -> Option<Pixels> {
        let view = view_name(parent_page_of(section));
        let index = self
            .drawn
            .iter()
            .position(|drawn| drawn.whole && drawn.name == view)?;
        let page = self.handle.bounds_for_item(index)?;
        let top = *self.section_tops.borrow().get(section)?;
        let above = px(room_above(&Anchor::Section(String::new())));
        Some(page.top() + top - self.handle.bounds().top() - above)
    }

    /// The section of a registered page that starts last above `top`.
    fn section_in_registered_page(
        &self,
        view: &Drawn,
        page: Pixels,
        top: Pixels,
    ) -> Option<String> {
        self.section_tops
            .borrow()
            .iter()
            .filter(|(section, below)| {
                view.whole
                    && view.name == view_name(parent_page_of(section))
                    && page + **below <= top
            })
            .max_by_key(|(_, below)| **below)
            .map(|(section, _)| section.clone().into_owned())
    }

    /// Learns the heights of the last frame and keeps the view still when a part above it turned
    /// out higher or lower than its empty box was.
    fn learn_heights(&mut self, heights: &mut KnownHeights) {
        let view = self.handle.bounds();
        if view.size.width != heights.width && view.size.width > px(0.0) {
            heights.width = view.size.width;
            heights.of.clear();
        }
        let view_top = view.top() - self.handle.offset().y;
        let mut moved = px(0.0);
        for (index, drawn) in self.drawn.iter().enumerate().filter(|(_, d)| d.whole) {
            let Some(item) = self.handle.bounds_for_item(index) else {
                continue;
            };
            heights.of.insert(drawn.name.clone(), item.size.height);
            if let Some(expected) = drawn.expected
                && item.top() - moved + expected <= view_top
            {
                moved += item.size.height - expected;
            }
        }
        if moved != px(0.0) && self.target.is_none() {
            let offset = self.handle.offset();
            self.handle.set_offset(point(offset.x, offset.y - moved));
            self.followed -= moved;
        }
    }

    /// Moves to the wanted page or section at once when every height above it is known.
    fn move_to(&mut self, items: &[Item], places: &[Place]) -> Pixels {
        let at = |anchor: &Anchor| {
            items
                .iter()
                .position(|item| item.anchor.as_ref() == Some(anchor))
        };
        let Some(target) = &self.target else {
            return -self.handle.offset().y;
        };
        let section = match target {
            Anchor::Row(setting) => Anchor::Section(catalogue_section_of(setting).to_owned()),
            other => other.clone(),
        };
        let found = at(&section).or_else(|| match &section {
            Anchor::Section(id) => at(&Anchor::Page(parent_page_of(id).to_owned())),
            _ => None,
        });
        let Some(index) = found else {
            return -self.handle.offset().y;
        };
        let above = items[index].anchor.as_ref().map_or(0.0, room_above);
        let top = (places[index].top - px(above)).max(px(0.0));
        if places[..index].iter().all(|place| place.known) {
            self.handle.set_offset(point(self.handle.offset().x, -top));
            self.moved_to = Some(top);
            if self.target == items[index].anchor {
                self.target = None;
                self.landed = true;
            }
        }
        top
    }

    fn scroll_top_for(&self, target: &Anchor) -> Option<Pixels> {
        let setting = match target {
            Anchor::Page(_) => return self.top_of(target),
            Anchor::Section(section) => {
                let page = Anchor::Page(parent_page_of(section).to_owned());
                return self
                    .top_of(target)
                    .or_else(|| self.top_in_registered_page(section))
                    .or_else(|| self.top_of(&page));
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

    /// Remembers which section the row `key` is in.
    pub(crate) fn place_row(&mut self, key: &str) {
        if let Some(section) = &self.drawing
            && self.rows.get(key) != Some(section)
        {
            self.rows.insert(key.to_owned(), section.clone());
        }
    }

    /// Scrolls to the target and returns it.
    fn settle(&mut self) -> Option<Anchor> {
        self.landed = true;
        self.moved_to = None;
        let target = self.target.take()?;
        if let Some(top) = self.scroll_top_for(&target) {
            let top = top.min(self.handle.max_offset().y).max(px(0.0));
            self.handle.set_offset(point(self.handle.offset().x, -top));
            self.followed = -top;
        }
        Some(target)
    }

    /// Marks the page in view again after the parts changed without a scroll.
    pub(crate) fn follow_new_parts(&mut self) {
        self.drawn.clear();
        self.followed = Pixels::MAX;
    }

    pub(crate) fn show_from_top(&mut self) {
        self.target = None;
        self.moved_to = None;
        self.handle
            .set_offset(point(self.handle.offset().x, px(0.0)));
        self.follow_new_parts();
    }

    /// The page and section at the top of the view, when it was scrolled since the last call.
    fn scrolled_to(&mut self) -> Option<(String, Option<String>)> {
        let only_measured = self.handle.bounds().size.height == px(0.0);
        if only_measured {
            return None;
        }
        let offset = self.handle.offset().y;
        if let Some(top) = self.moved_to.take() {
            self.followed = -top.min(self.handle.max_offset().y).max(px(0.0));
        }
        if self.target.is_some() || self.drawn.is_empty() || offset == self.followed {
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
            match &drawn.anchor {
                Some(Anchor::Section(section)) if above || at.is_none() => {
                    at = Some((parent_page_of(section).to_owned(), Some(section.clone())));
                }
                Some(Anchor::Page(page))
                    if (above || at.is_none()) && !self.has_sections(index) =>
                {
                    at = Some((page.clone(), None));
                }
                None => {
                    let section = self
                        .handle
                        .bounds_for_item(index)
                        .and_then(|item| self.section_in_registered_page(drawn, item.top(), top));
                    if let Some(section) = section {
                        at = Some((parent_page_of(&section).to_owned(), Some(section)));
                    }
                }
                _ => {}
            }
        }
        at
    }

    fn has_sections(&self, page: usize) -> bool {
        let next = self.drawn.get(page + 1);
        next.is_some_and(|next| matches!(next.anchor, Some(Anchor::Section(_))))
    }
}

fn heights_differ(handle: &ScrollHandle, expected: &[Option<Pixels>]) -> bool {
    expected.iter().enumerate().any(|(index, expected)| {
        expected
            .zip(handle.bounds_for_item(index))
            .is_some_and(|(expected, item)| (item.size.height - expected).abs() > px(0.5))
    })
}

fn view_name(page: &str) -> String {
    format!("view {page}")
}

fn room_above(anchor: &Anchor) -> f32 {
    match anchor {
        Anchor::Page(_) => CONTENT_TOP + HEADING_TOP,
        Anchor::Section(_) | Anchor::Row(_) => CONTENT_TOP,
    }
}

fn places(items: &[Item], heights: &KnownHeights) -> Vec<Place> {
    let mut y = px(CONTENT_TOP);
    items
        .iter()
        .map(|item| {
            let known = heights.of.get(&item.name).copied();
            let place = Place {
                top: y + px(item.margin),
                height: known.unwrap_or(px(item.guess)),
                known: known.is_some(),
            };
            y = place.top + place.height + px(ROW_GAP);
            place
        })
        .collect()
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
        self.modified = self.modified_now(cx);
        let items = self.column_items(window, cx);
        let drawn_with = (body_text_px(cx), self.i18n.read(cx).language().to_owned());
        let heights = cx.default_global::<KnownHeights>();
        if heights.drawn_with.as_ref() != Some(&drawn_with) {
            heights.drawn_with = Some(drawn_with);
            heights.of.clear();
        }
        self.column.learn_heights(heights);
        let places = places(&items, heights);
        let top = self.column.move_to(&items, &places);
        let whole = self.near_the_view(&items, &places, top, window, cx);
        let guessed = places
            .iter()
            .zip(&whole)
            .any(|(p, whole)| *whole && !p.known);

        let mut children = Vec::with_capacity(items.len());
        let mut drawn = Vec::with_capacity(items.len());
        for ((item, place), whole) in items.into_iter().zip(places).zip(whole) {
            children.push(if whole {
                self.render_item(item.content, item.margin, item.anchor.as_ref(), window, cx)
            } else {
                div()
                    .mt(px(item.margin))
                    .h(place.height)
                    .flex_shrink_0()
                    .into_any_element()
            });
            drawn.push(Drawn {
                anchor: item.anchor,
                name: item.name,
                expected: place.known.then_some(place.height),
                whole,
            });
        }
        let appeared = self.column.drawn.is_empty() && !drawn.is_empty();
        self.column.drawn = drawn;
        if self.column.target.is_some() && self.column.handle.bounds().size.height > px(0.0) {
            cx.on_next_frame(window, |this, window, cx| {
                if let Some(Anchor::Row(setting)) = this.column.settle() {
                    this.land_on_row(&setting, window, cx);
                }
                cx.notify();
            });
        } else if guessed || appeared || self.column.target.is_some() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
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
            .children(children);
        let handle = self.column.handle.clone();
        let drawn_for = handle.bounds().size;
        let expected: Vec<_> = self
            .column
            .drawn
            .iter()
            .map(|drawn| drawn.expected.filter(|_| drawn.whole))
            .collect();
        let panel = cx.weak_entity();
        div()
            .on_children_prepainted(move |_, window, _| {
                let resized = handle.bounds().size != drawn_for;
                if resized || heights_differ(&handle, &expected) {
                    let panel = panel.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(rgba(c.panel))
            .child(rows)
            .into_any_element()
    }

    /// Which parts are drawn whole: those in and next to the view, those above it whose height
    /// isn't known, and those around the focus, so that Tab finds the next field.
    fn near_the_view(
        &self,
        items: &[Item],
        places: &[Place],
        top: Pixels,
        window: &Window,
        cx: &App,
    ) -> Vec<bool> {
        if window.is_a11y_active() {
            return vec![true; items.len()];
        }
        let view = self.column.view_height();
        let end = places.last().map_or(px(0.0), |last| last.top + last.height);
        let top = top.min(end + px(CONTENT_BOTTOM) - view).max(px(0.0));
        let (from, to) = (top - px(NEAR), top + view + px(NEAR));
        let row = self.focused_row(window, cx);
        let focused = row
            .and_then(|key| self.column.rows.get(key))
            .and_then(|at| {
                items
                    .iter()
                    .position(|item| item.anchor.as_ref() == Some(at))
            });
        let searching = self
            .search_field
            .as_ref()
            .is_some_and(|field| field.focus_handle(cx).is_focused(window));
        let focus_in_view = row.is_none() && !searching && window.focused(cx).is_some();
        items
            .iter()
            .zip(places)
            .enumerate()
            .map(|(index, (item, place))| {
                let near = place.top <= to && (place.top + place.height >= from || !place.known);
                let around_focus = focused.is_some_and(|at| index.abs_diff(at) <= 1);
                let has_other_fields = match &item.content {
                    Content::Heading { .. } | Content::Text(_) => false,
                    Content::Section(_, section, _) => has_own_view(section, cx),
                    Content::Project(_, section) => section.has_other_fields(),
                    _ => true,
                };
                let maybe_focused = focus_in_view
                    && has_other_fields
                    && self
                        .column
                        .drawn
                        .iter()
                        .any(|drawn| drawn.whole && drawn.name == item.name);
                near || around_focus || maybe_focused
            })
            .collect()
    }

    fn column_items(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<Item> {
        let mut items = Vec::new();
        if self.render_file_problem(window, cx).is_some() {
            items.push(Item::plain("file problem", Content::FileProblem));
        }
        if self.landing_note.is_some() {
            items.push(Item::plain("landing note", Content::LandingNote));
        }
        if let Some(text) = self.no_results(cx) {
            items.push(Item::plain("no results", Content::Text(text)));
        }
        if self.tab(cx) == SettingsTab::Project
            && let Some(project) = self.project_items(window, cx)
        {
            items.extend(project);
            return items;
        }
        for entry in self.sidebar_entries(cx) {
            let SidebarEntryKind::Page { page_id, .. } = entry.kind else {
                continue;
            };
            let first = items.is_empty();
            items.push(Item::heading(&page_id, entry.label.into(), first));
            let registered = SettingsPageId::new(page_id.clone());
            if self.has_external_view(&registered, cx) {
                items.push(Item::page(registered));
            } else if page_id == SHORTCUTS_PAGE {
                items.push(Item::plain("shortcuts", Content::Shortcuts));
            } else {
                let sections = self.page_sections(&page_id, cx).into_iter().enumerate();
                items.extend(sections.map(|(index, (id, rows))| {
                    let count = rows.len();
                    Item::section(id, index, count, Content::Section(index, id, rows))
                }));
            }
        }
        if !self.search_query().trim().is_empty() {
            items.push(Item::plain("shortcut results", Content::ShortcutResults));
        }
        items
    }

    fn render_item(
        &mut self,
        content: Content,
        margin: f32,
        anchor: Option<&Anchor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        self.column.drawing = anchor.cloned();
        match content {
            Content::FileProblem => self
                .render_file_problem(window, cx)
                .unwrap_or_else(|| div().into_any_element()),
            Content::LandingNote => self
                .render_landing_note(window, cx)
                .unwrap_or_else(|| div().into_any_element()),
            Content::Text(text) => self.render_empty_search(text, window, cx),
            Content::Heading { title } => div()
                .mt(px(margin))
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(2.0))
                        .text_size(px(HEADING_TEXT))
                        .line_height(line_of(HEADING_TEXT, cx))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(c.text))
                        .child(title),
                )
                .into_any_element(),
            Content::Page(page) => self
                .ensure_external_view(&page, window, cx)
                .map_or_else(|| div().into_any_element(), IntoElement::into_any_element),
            Content::Shortcuts => {
                let shortcuts = self.shortcuts_page(window, cx);
                let room = self.column.view_height();
                shortcuts.update(cx, |page, _| {
                    page.set_height(room - px(SHORTCUTS_ROOM_BELOW));
                });
                shortcuts.into_any_element()
            }
            Content::Section(index, id, rows) => self.render_section(index, id, rows, window, cx),
            Content::Project(index, section) => {
                self.render_project_section(index, section, window, cx)
            }
            Content::ShortcutResults => self
                .shortcut_results(window, cx)
                .unwrap_or_else(|| div().into_any_element()),
        }
    }

    fn render_landing_note(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.landing_note.clone()?;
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
        Some(inline_bar("settings-landing-note", note, window, cx).into_any_element())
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

    fn render_empty_search(
        &self,
        text: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let clear = (!self.search_query().trim().is_empty()).then(|| {
            Button::new("settings-empty-clear-search", self.tr("options-clear", cx))
                .icon("clear")
                .on_click(cx.listener(|this, _, _, cx| this.show_search("", cx)))
        });
        section_card(&c)
            .px(px(24.0))
            .py(px(32.0))
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(
                div()
                    .size(px(36.0))
                    .rounded(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(c.raised))
                    .border_1()
                    .border_color(rgba(c.line))
                    .children(icon_element("search", 18.0, c.muted, false, window, cx)),
            )
            .child(div().text_center().text_color(rgba(c.muted)).child(text))
            .children(clear)
            .into_any_element()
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
        let dir = program_direction(cx);
        let mut args = FluentArgs::new();
        args.set("count", matches.len() as i64);
        let show_all = self
            .i18n
            .read(cx)
            .format("options-show-all-shortcuts", &args);
        let mut card = section_card(&c);
        for (idx, (name, key)) in matches.into_iter().take(SHORTCUT_RESULTS).enumerate() {
            if idx > 0 {
                card = card.child(card_divider(&c));
            }
            card = card.child(
                div()
                    .px(px(ROW_PAD_X))
                    .py(px(10.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgba(c.text))
                            .child(name),
                    )
                    .when_some(key, |el, key| {
                        el.child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(rgba(c.raised))
                                .border_1()
                                .border_color(rgba(c.line))
                                .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgba(c.muted))
                                .child(key),
                        )
                    }),
            );
        }
        card = card.child(card_divider(&c)).child(
            div()
                .px(px(ROW_PAD_X))
                .py(px(10.0))
                .flex()
                .flex_row_for(dir)
                .child(
                    LinkButton::new("settings-all-shortcuts", show_all)
                        .icon("hotkeys")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_shortcuts_for(&words, window, cx);
                        })),
                ),
        );
        Some(
            div()
                .mt(px(PAGE_GAP - ROW_GAP))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .px(px(2.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(c.text))
                        .child(self.tr("options-shortcuts", cx)),
                )
                .child(card)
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
pub(crate) mod tests {
    use gpui::{AppContext as _, Entity, Render, TestAppContext, VisualTestContext, size};
    use hikari_settings::{Defaults, SettingLink, WindowId, ids};
    use hikari_shell::{
        I18nEntity, SettingsEntity, SettingsPageMeta, SettingsPageRegistration,
        SettingsPageRegistry, SettingsPageState, SettingsSectionMeta, ensure_theme_initialized,
    };

    use super::*;

    fn new_settings(cx: &mut TestAppContext) -> Entity<SettingsEntity> {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        cx.new(|_| SettingsEntity::in_memory(Defaults::default()))
    }

    fn open(
        settings: Entity<SettingsEntity>,
        cx: &mut TestAppContext,
    ) -> (Entity<SettingsPanelView>, &mut VisualTestContext) {
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (panel, cx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));
        draw_all_frames(cx);
        (panel, cx)
    }

    pub(crate) fn draw_all_frames(cx: &mut VisualTestContext) {
        for _ in 0..20 {
            cx.run_until_parked();
            if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
                return;
            }
        }
        panic!("the column never stops asking for frames");
    }

    fn resize(width: f32, height: f32, cx: &mut VisualTestContext) {
        cx.simulate_resize(size(px(width), px(height)));
        draw_all_frames(cx);
    }

    fn assert_view_is_filled(panel: &Entity<SettingsPanelView>, cx: &VisualTestContext) {
        panel.read_with(cx, |panel, _| {
            let column = &panel.column;
            let view = column.handle.bounds();
            let (from, to) = (view.top(), view.bottom());
            let scrolled = column.handle.offset().y;
            let empty: Vec<_> = column
                .drawn
                .iter()
                .enumerate()
                .filter(|(_, drawn)| !drawn.whole)
                .filter_map(|(index, drawn)| Some((drawn, column.handle.bounds_for_item(index)?)))
                .filter(|(_, at)| at.bottom() + scrolled > from && at.top() + scrolled < to)
                .map(|(drawn, _)| &drawn.name)
                .collect();
            assert!(empty.is_empty(), "{view:?}: {empty:?}");
        });
    }

    #[gpui::test]
    fn the_view_is_filled_when_it_is_higher_than_before(cx: &mut TestAppContext) {
        let settings = new_settings(cx);
        let (panel, window) = open(settings.clone(), cx);
        resize(960.0, 1200.0, window);
        assert_view_is_filled(&panel, window);
        window.update(|window, _| window.remove_window());

        let (panel, window) = open(settings, cx);
        assert_view_is_filled(&panel, window);
        resize(960.0, 500.0, window);
        resize(960.0, 1200.0, window);
        assert_view_is_filled(&panel, window);
    }

    #[gpui::test]
    fn a_page_stays_at_the_top_when_the_part_above_it_grew(cx: &mut TestAppContext) {
        let settings = new_settings(cx);
        let (panel, cx) = open(settings, cx);
        resize(960.0, 500.0, cx);
        let grid = Anchor::Page("grid".to_owned());
        panel.update(cx, |panel, cx| panel.select_page("grid", cx));
        draw_all_frames(cx);

        let mut above = String::new();
        panel.update(cx, |panel, cx| {
            let drawn = &panel.column.drawn;
            let at = drawn.iter().position(|d| d.anchor.as_ref() == Some(&grid));
            above.clone_from(&drawn[at.expect("grid") - 1].name);
            panel.select_page("general", cx);
        });
        draw_all_frames(cx);
        panel.update(cx, |panel, cx| {
            let heights = cx.default_global::<KnownHeights>();
            *heights.of.get_mut(&above).expect("known") -= px(15.0);
            panel.select_page("grid", cx);
        });
        draw_all_frames(cx);
        panel.read_with(cx, |panel, _| {
            let top = panel.column.top_of(&grid).expect("drawn");
            assert_eq!(panel.column.handle.offset().y, -top);
        });
    }

    #[gpui::test]
    fn page_list_and_rows_stay_together(cx: &mut TestAppContext) {
        let settings = new_settings(cx);
        let (panel, cx) = open(settings.clone(), cx);
        resize(960.0, 500.0, cx);

        panel.read_with(cx, |panel, _| {
            let drawn = &panel.column.drawn;
            assert!(drawn[0].whole && !drawn[drawn.len() - 1].whole);
        });
        for section in ["audio.playback", "video.view"] {
            panel.update(cx, |panel, cx| panel.select_section(section, cx));
            draw_all_frames(cx);
            panel.read_with(cx, |panel, _| {
                let at = Anchor::Section(section.to_owned());
                let top = panel.column.top_of(&at).expect("drawn");
                assert!(top > px(0.0));
                assert_eq!(panel.column.handle.offset().y, -top, "{section}");
                let whole = |d: &Drawn| d.anchor.as_ref() == Some(&at) && d.whole;
                assert!(panel.column.drawn.iter().any(whole), "{section}");
                assert_eq!(panel.active_section(), Some(section));
            });
        }

        panel.update(cx, |panel, cx| {
            let playback = Anchor::Section("audio.playback".to_owned());
            let top = panel.column.top_of(&playback).expect("drawn");
            panel.column.handle.set_offset(point(px(0.0), -top));
            cx.notify();
        });
        draw_all_frames(cx);
        panel.read_with(cx, |panel, cx| {
            assert_eq!(panel.active_section(), Some("audio.playback"));
            assert_eq!(panel.active_page(), "audio");
            let saved = settings
                .read(cx)
                .text(ids::WORKSPACE_SETTINGS_PAGE, WindowId::YOURS);
            assert_eq!(saved, "audio");
        });

        panel.update(cx, |panel, cx| {
            panel.column.handle.set_offset(point(px(0.0), px(0.0)));
            cx.notify();
        });
        draw_all_frames(cx);
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.active_section(), Some("general.language"));
        });

        panel.update(cx, |panel, cx| panel.select_section("video.view", cx));
        draw_all_frames(cx);
        panel.update(cx, |panel, cx| panel.set_search_query("playback", cx));
        draw_all_frames(cx);
        let found = panel.read_with(cx, |panel, _| {
            assert_eq!(panel.column.handle.offset().y, px(0.0));
            panel.active_section().expect("a match").to_owned()
        });
        assert_ne!(found, "video.view");

        panel.update(cx, |panel, cx| panel.set_search_query("", cx));
        draw_all_frames(cx);
        panel.read_with(cx, |panel, _| {
            let top = panel.column.top_of(&Anchor::Section(found.clone()));
            assert_eq!(panel.column.handle.offset().y, -top.expect("drawn"));
            assert_eq!(panel.active_section(), Some(found.as_str()));
        });
    }

    struct TallPage(Entity<SettingsPageState>);

    impl Render for TallPage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let tops = &self.0.read(cx).section_tops;
            tops.borrow_mut()
                .extend([("ai.models".into(), px(0.0)), ("ai.mcp".into(), px(900.0))]);
            div().min_h(px(1800.0))
        }
    }

    struct TallPageRegistration;

    impl SettingsPageRegistration for TallPageRegistration {
        fn meta(&self) -> SettingsPageMeta {
            let section = |id: &'static str| SettingsSectionMeta {
                id: id.into(),
                title_ftl: "options-mcp".into(),
                literal_title: None,
                keywords_ftl: None,
                project: false,
                setting_ids: Vec::new(),
            };
            SettingsPageMeta {
                id: SettingsPageId::new("ai"),
                title_ftl: "options-ai".into(),
                icon: None,
                order: 0,
                supports_project_tab: false,
                sections: vec![section("ai.models"), section("ai.mcp")],
            }
        }

        fn build(
            &self,
            state: Entity<SettingsPageState>,
            _: &mut Window,
            cx: &mut App,
        ) -> gpui::AnyView {
            cx.new(|_| TallPage(state)).into()
        }
    }

    #[gpui::test]
    fn the_page_list_reaches_the_sections_of_a_registered_page(cx: &mut TestAppContext) {
        let settings = new_settings(cx);
        cx.update(|cx| {
            cx.default_global::<SettingsPageRegistry>()
                .register(TallPageRegistration);
        });
        let (panel, cx) = open(settings, cx);
        resize(960.0, 500.0, cx);
        panel.update(cx, |panel, cx| panel.select_section("ai.mcp", cx));
        draw_all_frames(cx);
        let mcp = panel.read_with(cx, |panel, _| {
            let page = Anchor::Page("ai".to_owned());
            let offset = panel.column.handle.offset().y;
            assert!(-offset > panel.column.top_of(&page).expect("drawn") + px(900.0));
            assert_eq!(panel.active_section(), Some("ai.mcp"));
            offset
        });

        for (up, section) in [(300.0, "ai.models"), (0.0, "ai.mcp")] {
            panel.update(cx, |panel, cx| {
                let at = point(px(0.0), mcp + px(up));
                panel.column.handle.set_offset(at);
                cx.notify();
            });
            draw_all_frames(cx);
            panel.read_with(cx, |panel, _| {
                assert_eq!(panel.active_section(), Some(section));
            });
        }

        panel.update(cx, |panel, cx| panel.select_page("ai", cx));
        draw_all_frames(cx);
        panel.update(cx, |panel, cx| {
            let link = SettingLink {
                setting: "ai.mcp".to_owned(),
                project: false,
            };
            panel.open_link(&link, cx);
            assert_eq!(panel.search_query(), "");
        });
        draw_all_frames(cx);
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.column.handle.offset().y, mcp);
        });
    }

    struct AccountTestPage(Entity<SettingsPageState>);

    impl Render for AccountTestPage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let tops = &self.0.read(cx).section_tops;
            tops.borrow_mut().extend([
                ("account.profile".into(), px(0.0)),
                ("account.git_sites".into(), px(320.0)),
                ("account.privacy".into(), px(680.0)),
            ]);
            div().min_h(px(1200.0))
        }
    }

    struct AccountTestPageRegistration;

    impl SettingsPageRegistration for AccountTestPageRegistration {
        fn meta(&self) -> SettingsPageMeta {
            SettingsPageMeta {
                id: SettingsPageId::new("account"),
                title_ftl: "accounts-settings-title".into(),
                icon: Some("account".into()),
                order: 1150,
                supports_project_tab: false,
                sections: vec![
                    SettingsSectionMeta {
                        id: "account.profile".into(),
                        title_ftl: "accounts-settings-section-profile".into(),
                        literal_title: None,
                        keywords_ftl: Some("accounts-settings-keywords".into()),
                        project: false,
                        setting_ids: Vec::new(),
                    },
                    SettingsSectionMeta {
                        id: "account.git_sites".into(),
                        title_ftl: "source-control-accounts-sites".into(),
                        literal_title: None,
                        keywords_ftl: Some("source-control-accounts-keywords".into()),
                        project: false,
                        setting_ids: Vec::new(),
                    },
                    SettingsSectionMeta {
                        id: "account.privacy".into(),
                        title_ftl: "accounts-settings-section-privacy".into(),
                        literal_title: None,
                        keywords_ftl: Some("accounts-settings-keywords".into()),
                        project: false,
                        setting_ids: Vec::new(),
                    },
                ],
            }
        }

        fn build(
            &self,
            state: Entity<SettingsPageState>,
            _: &mut Window,
            cx: &mut App,
        ) -> gpui::AnyView {
            cx.new(|_| AccountTestPage(state)).into()
        }
    }

    #[gpui::test]
    fn legacy_accounts_deep_links_route_to_account_git_sites_section(cx: &mut TestAppContext) {
        let settings = new_settings(cx);
        cx.update(|cx| {
            cx.default_global::<SettingsPageRegistry>()
                .register(AccountTestPageRegistration);
        });
        settings.update(cx, |settings, cx| {
            let _ = settings.set(
                ids::WORKSPACE_SETTINGS_PAGE,
                hikari_settings::SettingValue::Text("accounts".to_owned()),
                cx,
            );
        });
        let (panel, cx) = open(settings, cx);

        panel.read_with(cx, |panel, cx| {
            assert_eq!(panel.active_page(), "account");
            assert_eq!(panel.active_section(), Some("account.git_sites"));
            let entries = panel.sidebar_entries(cx);
            let account_pages: Vec<&str> = entries
                .iter()
                .filter_map(|entry| match &entry.kind {
                    SidebarEntryKind::Page { page_id, .. }
                        if page_id == "account" || page_id == "accounts" =>
                    {
                        Some(page_id.as_str())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(account_pages, ["account"]);
            let sections: Vec<&str> = entries
                .iter()
                .filter_map(|entry| match &entry.kind {
                    SidebarEntryKind::Section {
                        page_id,
                        section_id,
                        ..
                    } if page_id == "account" => Some(section_id.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                sections,
                ["account.profile", "account.git_sites", "account.privacy"]
            );
        });

        resize(960.0, 500.0, cx);
        panel.update(cx, |panel, cx| {
            panel.select_section("account.git_sites", cx)
        });
        draw_all_frames(cx);
        let git_sites_offset = panel.read_with(cx, |panel, _| panel.column.handle.offset().y);
        assert!(git_sites_offset < px(0.0));

        for target in ["accounts", "accounts.sites"] {
            panel.update(cx, |panel, cx| panel.select_page("general", cx));
            draw_all_frames(cx);
            panel.update(cx, |panel, cx| panel.select_page(target, cx));
            draw_all_frames(cx);
            panel.read_with(cx, |panel, _| {
                assert_eq!(panel.active_page(), "account", "{target}");
                assert_eq!(
                    panel.active_section(),
                    Some("account.git_sites"),
                    "{target}"
                );
                assert_eq!(panel.column.handle.offset().y, git_sites_offset, "{target}");
            });
        }

        for link_target in ["accounts", "accounts.sites", "account.git_sites"] {
            panel.update(cx, |panel, cx| panel.select_page("general", cx));
            draw_all_frames(cx);
            panel.update(cx, |panel, cx| {
                panel.open_link(
                    &SettingLink {
                        setting: link_target.to_owned(),
                        project: false,
                    },
                    cx,
                );
                assert_eq!(panel.search_query(), "", "{link_target}");
            });
            draw_all_frames(cx);
            panel.read_with(cx, |panel, _| {
                assert_eq!(panel.active_page(), "account", "{link_target}");
                assert_eq!(
                    panel.active_section(),
                    Some("account.git_sites"),
                    "{link_target}"
                );
                assert_eq!(
                    panel.column.handle.offset().y,
                    git_sites_offset,
                    "{link_target}"
                );
            });
        }

        panel.update(cx, |panel, cx| panel.set_search_query("Codeberg", cx));
        draw_all_frames(cx);
        panel.read_with(cx, |panel, cx| {
            let matching_sections: Vec<String> = panel
                .sidebar_entries(cx)
                .into_iter()
                .filter_map(|entry| match entry.kind {
                    SidebarEntryKind::Section { section_id, .. } => Some(section_id),
                    SidebarEntryKind::Page { .. } => None,
                })
                .collect();
            assert!(matching_sections.iter().any(|id| id == "account.git_sites"));
        });
    }
}
