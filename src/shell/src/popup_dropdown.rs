use std::sync::{Arc, Mutex};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollEvent,
    SharedString, Size, Task, Window, WindowHandle, WindowId, accesskit, div, prelude::*, px,
};
use hikari_theme::{ThemeMetrics, UiFontStyled as _};

use crate::adapters::I18nEntity;
use crate::controls::{ControlColours, FieldLook, field_frame, rgba};
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
};
use crate::popup_window::{
    PopupHold, PopupSide, PopupWindowSpec, close_on_focus_loss, hold_host_open,
    popup_window_options,
};

/// qt-final's combo box list never shows a filter field; typing jumps to a matching item.
pub const DEFAULT_FILTER_THRESHOLD: usize = usize::MAX;
const SCREEN_MARGIN: f32 = 8.0;
const HORIZONTAL_PADDING: f32 = 24.0;
const SCROLLBAR_GUTTER: f32 = 12.0;
const BORDER_VERTICAL: f32 = 4.0;
const MIN_POPUP_WIDTH: f32 = 80.0;
const FILTER_BAR_EXTRA_HEIGHT: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupPlacementSide {
    Below,
    Above,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupDropdownLayout {
    pub bounds: Bounds<Pixels>,
    pub side: PopupPlacementSide,
    pub scrollable: bool,
    pub visible_rows: usize,
    pub row_height: Pixels,
    pub filter_height: Pixels,
}

pub struct PopupDropdownGeometry;

impl PopupDropdownGeometry {
    /// Computes screen-space bounds for a floating dropdown popup anchored to `anchor`.
    /// Extends beyond small parent dialogs, fits the longest item width, stays inside `screen`,
    /// flips above the anchor when there is more room there, and enables scrolling if taller.
    pub fn place(
        anchor: Bounds<Pixels>,
        item_count: usize,
        max_item_width: Pixels,
        screen: Bounds<Pixels>,
        row_height: Pixels,
        filter_shown: bool,
    ) -> PopupDropdownLayout {
        let row_h = f32::from(row_height).max(18.0);
        let filter_h = if filter_shown {
            ThemeMetrics::CONTROL_HEIGHT + FILTER_BAR_EXTRA_HEIGHT
        } else {
            0.0
        };
        let screen_x = f32::from(screen.origin.x);
        let screen_y = f32::from(screen.origin.y);
        let screen_w = f32::from(screen.size.width).max(MIN_POPUP_WIDTH);
        let screen_h = f32::from(screen.size.height).max(row_h + BORDER_VERTICAL);
        let screen_right = screen_x + screen_w;
        let screen_bottom = screen_y + screen_h;

        let max_w = (screen_w - 2.0 * SCREEN_MARGIN).max(MIN_POPUP_WIDTH);
        let max_h = (screen_h - 2.0 * SCREEN_MARGIN).max(row_h + BORDER_VERTICAL);

        let rows_needed = item_count.max(1) as f32;
        let natural_h = BORDER_VERTICAL + filter_h + rows_needed * row_h;

        let anchor_top = f32::from(anchor.origin.y);
        let anchor_bottom = anchor_top + f32::from(anchor.size.height);
        let space_below = (screen_bottom - SCREEN_MARGIN - anchor_bottom).max(0.0);
        let space_above = (anchor_top - (screen_y + SCREEN_MARGIN)).max(0.0);

        let (side, available_h) = if natural_h <= space_below || space_below >= space_above {
            (PopupPlacementSide::Below, space_below)
        } else {
            (PopupPlacementSide::Above, space_above)
        };

        let target_h = if available_h >= row_h + filter_h + BORDER_VERTICAL {
            natural_h.min(available_h).min(max_h)
        } else {
            natural_h.min(max_h)
        };
        let scrollable = natural_h > target_h + 0.5;
        let list_h = (target_h - BORDER_VERTICAL - filter_h).max(row_h);
        let visible_rows = (list_h / row_h).floor().max(1.0) as usize;

        let desired_w = f32::from(anchor.size.width)
            .max(
                f32::from(max_item_width)
                    + HORIZONTAL_PADDING
                    + if scrollable { SCROLLBAR_GUTTER } else { 0.0 },
            )
            .max(MIN_POPUP_WIDTH);
        let width = desired_w.min(max_w);

        let min_x = screen_x + SCREEN_MARGIN;
        let max_x = (screen_right - SCREEN_MARGIN - width).max(min_x);
        let x = f32::from(anchor.origin.x).clamp(min_x, max_x);

        let raw_y = match side {
            PopupPlacementSide::Below => anchor_bottom,
            PopupPlacementSide::Above => anchor_top - target_h,
        };
        let min_y = screen_y + SCREEN_MARGIN;
        let max_y = (screen_bottom - SCREEN_MARGIN - target_h).max(min_y);
        let y = raw_y.clamp(min_y, max_y);

        PopupDropdownLayout {
            bounds: Bounds {
                origin: Point::new(px(x), px(y)),
                size: Size::new(px(width), px(target_h)),
            },
            side,
            scrollable,
            visible_rows,
            row_height: px(row_h),
            filter_height: px(filter_h),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupDropdownState {
    items: Vec<String>,
    selected: Option<usize>,
    highlighted: Option<usize>,
    filter: String,
    ime_preedit: Option<String>,
    typeahead: String,
    filter_threshold: usize,
    scroll_offset: usize,
}

impl PopupDropdownState {
    pub fn new(items: Vec<String>, selected: Option<usize>) -> Self {
        let valid_selected = selected.filter(|&i| i < items.len());
        let highlighted = valid_selected.or_else(|| (!items.is_empty()).then_some(0));
        Self {
            items,
            selected: valid_selected,
            highlighted,
            filter: String::new(),
            ime_preedit: None,
            typeahead: String::new(),
            filter_threshold: DEFAULT_FILTER_THRESHOLD,
            scroll_offset: 0,
        }
    }

    pub fn with_filter_threshold(mut self, threshold: usize) -> Self {
        self.filter_threshold = threshold;
        self
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selected
            .and_then(|i| self.items.get(i))
            .map(String::as_str)
    }

    pub fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    pub fn filters(&self) -> bool {
        self.items.len() > self.filter_threshold
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn ime_preedit(&self) -> Option<&str> {
        self.ime_preedit.as_deref()
    }

    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn matches(&self) -> Vec<usize> {
        if !self.filters() || self.filter.is_empty() {
            return (0..self.items.len()).collect();
        }
        let needle = self.filter.to_lowercase();
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item.to_lowercase().contains(&needle).then_some(i))
            .collect()
    }

    pub fn set_filter(&mut self, text: impl Into<String>) {
        self.filter = text.into();
        self.ime_preedit = None;
        self.scroll_offset = 0;
        let matches = self.matches();
        self.highlighted = if matches.is_empty() {
            None
        } else if self.highlighted.is_some_and(|h| matches.contains(&h)) {
            self.highlighted
        } else {
            matches.first().copied()
        };
    }

    pub fn append_filter_str(&mut self, text: &str) {
        if self.ime_preedit.is_some() {
            return;
        }
        let mut next = self.filter.clone();
        next.push_str(text);
        self.set_filter(next);
    }

    pub fn backspace_filter(&mut self) {
        if self.ime_preedit.is_some() {
            self.ime_preedit = None;
            return;
        }
        let mut next = self.filter.clone();
        next.pop();
        self.set_filter(next);
    }

    pub fn set_ime_composing(&mut self, preedit: Option<String>) {
        self.ime_preedit = preedit.filter(|s| !s.is_empty());
    }

    pub fn commit_ime(&mut self, committed: &str) {
        self.ime_preedit = None;
        let mut next = self.filter.clone();
        next.push_str(committed);
        self.set_filter(next);
    }

    pub fn typeahead_char(&mut self, ch: char, visible_rows: usize) -> bool {
        if self.filters() {
            self.append_filter_str(&ch.to_string());
            self.ensure_highlighted_visible(visible_rows);
            return true;
        }
        let lowered: String = ch.to_lowercase().collect();
        let mut candidate = self.typeahead.clone();
        candidate.push_str(&lowered);
        if let Some(found) = self.find_prefix(&candidate) {
            self.typeahead = candidate;
            self.highlighted = Some(found);
            self.ensure_highlighted_visible(visible_rows);
            return true;
        }
        if let Some(found) = self.find_prefix(&lowered) {
            self.typeahead = lowered;
            self.highlighted = Some(found);
            self.ensure_highlighted_visible(visible_rows);
            return true;
        }
        false
    }

    fn find_prefix(&self, prefix: &str) -> Option<usize> {
        self.items
            .iter()
            .position(|item| item.to_lowercase().starts_with(prefix))
    }

    pub fn move_highlight(&mut self, delta: isize, visible_rows: usize) {
        let matches = self.matches();
        if matches.is_empty() {
            self.highlighted = None;
            self.scroll_offset = 0;
            return;
        }
        let next_pos = match self
            .highlighted
            .and_then(|h| matches.iter().position(|&m| m == h))
        {
            Some(pos) => {
                let target = pos as isize + delta;
                target.clamp(0, (matches.len() - 1) as isize) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    matches.len() - 1
                }
            }
        };
        self.highlighted = Some(matches[next_pos]);
        self.ensure_highlighted_visible(visible_rows);
    }

    pub fn move_home(&mut self, visible_rows: usize) {
        let matches = self.matches();
        self.highlighted = matches.first().copied();
        self.ensure_highlighted_visible(visible_rows);
    }

    pub fn move_end(&mut self, visible_rows: usize) {
        let matches = self.matches();
        self.highlighted = matches.last().copied();
        self.ensure_highlighted_visible(visible_rows);
    }

    pub fn move_page(&mut self, delta_pages: isize, visible_rows: usize) {
        let step = visible_rows.max(1) as isize;
        self.move_highlight(delta_pages * step, visible_rows);
    }

    pub fn scroll_by_rows(&mut self, delta_rows: isize, visible_rows: usize) {
        let total = self.matches().len();
        let max_offset = total.saturating_sub(visible_rows.max(1));
        let next =
            (self.scroll_offset as isize + delta_rows).clamp(0, max_offset as isize) as usize;
        self.scroll_offset = next;
    }

    pub fn ensure_highlighted_visible(&mut self, visible_rows: usize) {
        let matches = self.matches();
        let vis = visible_rows.max(1);
        let max_offset = matches.len().saturating_sub(vis);
        self.scroll_offset = self.scroll_offset.min(max_offset);
        let Some(h) = self.highlighted else {
            return;
        };
        let Some(pos) = matches.iter().position(|&m| m == h) else {
            return;
        };
        if pos < self.scroll_offset {
            self.scroll_offset = pos;
        } else if pos >= self.scroll_offset + vis {
            self.scroll_offset = pos + 1 - vis;
        }
    }

    pub fn confirm(&mut self) -> Option<usize> {
        let matches = self.matches();
        let chosen = self.highlighted.filter(|h| matches.contains(h))?;
        self.selected = Some(chosen);
        Some(chosen)
    }

    pub fn select_index(&mut self, index: usize) -> Option<usize> {
        if index < self.items.len() {
            self.selected = Some(index);
            self.highlighted = Some(index);
            Some(index)
        } else {
            None
        }
    }

    pub fn max_item_width_estimate(&self, char_width_px: f32) -> Pixels {
        let max_chars = self
            .items
            .iter()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0);
        px(max_chars as f32 * char_width_px)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupDropdownOutcome {
    Selected(usize),
    Dismissed,
    TabOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupDropdownEvent {
    Resolved(PopupDropdownOutcome),
}

pub type PopupDropdownCallback = Box<dyn FnOnce(PopupDropdownOutcome, &mut App) + 'static>;

pub struct PopupDropdownSpec {
    pub items: Vec<String>,
    pub selected: Option<usize>,
    pub initial_filter: Option<String>,
    pub anchor_screen: Bounds<Pixels>,
    pub screen: Bounds<Pixels>,
    /// The host window and the anchor in its coordinates, which Wayland needs to place the list.
    pub host: Option<(AnyWindowHandle, Bounds<Pixels>)>,
    pub max_item_width: Option<Pixels>,
    pub filter_threshold: usize,
    pub aria_label: SharedString,
    pub i18n: Option<Entity<I18nEntity>>,
}

impl PopupDropdownSpec {
    pub fn new(
        items: Vec<String>,
        selected: Option<usize>,
        anchor_screen: Bounds<Pixels>,
        screen: Bounds<Pixels>,
        aria_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            items,
            selected,
            initial_filter: None,
            anchor_screen,
            screen,
            host: None,
            max_item_width: None,
            filter_threshold: DEFAULT_FILTER_THRESHOLD,
            aria_label: aria_label.into(),
            i18n: None,
        }
    }
}

pub struct PopupDropdownHandle {
    pub window: WindowHandle<PopupDropdownWindow>,
    pub view: Entity<PopupDropdownWindow>,
    pub layout: PopupDropdownLayout,
}

fn whole_rows(rows: f32, rest: &mut f32) -> isize {
    *rest += rows;
    let whole = rest.trunc();
    *rest -= whole;
    whole as isize
}

pub struct PopupDropdownWindow {
    state: PopupDropdownState,
    layout: PopupDropdownLayout,
    aria_label: SharedString,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    occlusion_id: Option<OcclusionId>,
    window_id: Option<WindowId>,
    on_outcome: Option<PopupDropdownCallback>,
    resolved: bool,
    wheel_rest: f32,
    _host_hold: Option<PopupHold>,
    _window_closed_sub: gpui::Subscription,
}

impl EventEmitter<PopupDropdownEvent> for PopupDropdownWindow {}

impl Focusable for PopupDropdownWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PopupDropdownWindow {
    pub fn state(&self) -> &PopupDropdownState {
        &self.state
    }

    pub fn layout(&self) -> PopupDropdownLayout {
        self.layout
    }

    pub fn set_ime_composing(&mut self, preedit: Option<String>, cx: &mut Context<Self>) {
        self.state.set_ime_composing(preedit);
        cx.notify();
    }

    pub fn commit_ime(&mut self, text: &str, cx: &mut Context<Self>) {
        self.state.commit_ime(text);
        self.state
            .ensure_highlighted_visible(self.layout.visible_rows);
        cx.notify();
    }

    pub fn handle_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let vis = self.layout.visible_rows;
        match key {
            "escape" => {
                self.finish(PopupDropdownOutcome::Dismissed, Some(window), cx);
                true
            }
            "tab" => {
                self.finish(PopupDropdownOutcome::TabOut, Some(window), cx);
                true
            }
            "enter" => {
                if let Some(idx) = self.state.confirm() {
                    self.finish(PopupDropdownOutcome::Selected(idx), Some(window), cx);
                } else {
                    self.finish(PopupDropdownOutcome::Dismissed, Some(window), cx);
                }
                true
            }
            "down" => {
                self.state.move_highlight(1, vis);
                cx.notify();
                true
            }
            "up" => {
                self.state.move_highlight(-1, vis);
                cx.notify();
                true
            }
            "home" => {
                self.state.move_home(vis);
                cx.notify();
                true
            }
            "end" => {
                self.state.move_end(vis);
                cx.notify();
                true
            }
            "pagedown" => {
                self.state.move_page(1, vis);
                cx.notify();
                true
            }
            "pageup" => {
                self.state.move_page(-1, vis);
                cx.notify();
                true
            }
            "backspace" => {
                if self.state.filters() {
                    self.state.backspace_filter();
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            _ => {
                let text = key_char
                    .filter(|s| !s.is_empty())
                    .or_else(|| (key.chars().count() == 1).then_some(key));
                if let Some(t) = text
                    && let Some(ch) = t.chars().next()
                    && !ch.is_control()
                {
                    if self.state.filters() {
                        self.state.append_filter_str(t);
                        self.state.ensure_highlighted_visible(vis);
                        cx.notify();
                        return true;
                    } else if self.state.typeahead_char(ch, vis) {
                        cx.notify();
                        return true;
                    }
                }
                false
            }
        }
    }

    pub fn select_row(&mut self, item_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(idx) = self.state.select_index(item_index) {
            self.finish(PopupDropdownOutcome::Selected(idx), Some(window), cx);
        }
    }

    pub fn dismiss(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.finish(PopupDropdownOutcome::Dismissed, window, cx);
    }

    fn finish(
        &mut self,
        outcome: PopupDropdownOutcome,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.resolved {
            return;
        }
        self.resolved = true;
        self._host_hold = None;
        release_global_occlusion(&mut self.occlusion_id, cx);
        cx.emit(PopupDropdownEvent::Resolved(outcome));
        if let Some(cb) = self.on_outcome.take() {
            cx.defer(move |cx| cb(outcome, cx));
        }
        if let Some(win) = window {
            win.remove_window();
        }
        cx.notify();
    }
}

impl Render for PopupDropdownWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        if !self.resolved && self.occlusion_id.is_none() {
            self.occlusion_id = acquire_global_occlusion(Some(win_id), OcclusionRegion::Window, cx);
        }

        let colours = ControlColours::active(cx);
        let panel = rgba(colours.panel);
        let border = rgba(colours.line);
        let text = rgba(colours.text);
        let muted = rgba(colours.muted);
        let select = rgba(colours.select);

        let dir = self
            .i18n
            .as_ref()
            .map(|i| i.read(cx).direction())
            .unwrap_or_default();
        let filter_placeholder: SharedString = self
            .i18n
            .as_ref()
            .map(|i| SharedString::from(i.read(cx).get("automation-type-to-filter").into_owned()))
            .unwrap_or_else(|| SharedString::from(""));

        let matches = self.state.matches();
        let vis = self.layout.visible_rows.max(1);
        let start = self.state.scroll_offset().min(matches.len());
        let end = (start + vis).min(matches.len());
        let row_h = self.layout.row_height;

        let mut root = div()
            .id("hikari-popup-dropdown")
            .track_focus(&self.focus_handle)
            .size_full()
            .ui_font(cx)
            .p(px(1.0))
            .bg(panel)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                if ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform {
                    return;
                }
                if this.handle_key(ks.key.as_str(), ks.key_char.as_deref(), window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _window, cx| {
                let row_height = this.layout.row_height;
                let rows = event.delta.pixel_delta(row_height).y / row_height;
                let step = whole_rows(-rows, &mut this.wheel_rest);
                if step != 0 {
                    this.state.scroll_by_rows(step, this.layout.visible_rows);
                    cx.notify();
                }
            }));

        if self.state.filters() {
            let shown_filter: SharedString = if let Some(pre) = self.state.ime_preedit() {
                SharedString::from(format!("{}{}", self.state.filter(), pre))
            } else if !self.state.filter().is_empty() {
                SharedString::from(self.state.filter().to_owned())
            } else {
                filter_placeholder.clone()
            };
            let is_placeholder =
                self.state.filter().is_empty() && self.state.ime_preedit().is_none();
            root = root.child(
                div()
                    .id("hikari-popup-dropdown-filter")
                    .role(accesskit::Role::TextInput)
                    .aria_label(filter_placeholder)
                    .aria_value(SharedString::from(self.state.filter().to_owned()))
                    .h(self.layout.filter_height)
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(ThemeMetrics::SPACING[0]))
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .child(
                        field_frame(
                            FieldLook {
                                editing: true,
                                ..FieldLook::default()
                            },
                            &colours,
                        )
                        .w_full()
                        .px(px(8.0))
                        .text_align_for(dir)
                        .text_color(if is_placeholder { muted } else { text })
                        .child(shown_filter),
                    ),
            );
        }

        let mut list = div()
            .id("hikari-popup-dropdown-list")
            .role(accesskit::Role::ListBox)
            .aria_label(self.aria_label.clone())
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden();

        for &item_idx in &matches[start..end] {
            let label = SharedString::from(self.state.items()[item_idx].clone());
            let is_highlighted = self.state.highlighted() == Some(item_idx);
            let is_selected = self.state.selected() == Some(item_idx);
            let mut row = div()
                .id(("hikari-popup-dropdown-row", item_idx))
                .role(accesskit::Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_selected(is_highlighted || is_selected)
                .h(row_h)
                .px(px(6.0))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .cursor_pointer()
                .text_align_for(dir)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.select_row(item_idx, window, cx);
                    }),
                );
            row = row.text_color(text).hover(move |s| s.bg(select));
            if is_highlighted {
                row = row.bg(select);
            }
            if is_selected {
                row = row.font_weight(gpui::FontWeight::SEMIBOLD);
            }
            list = list.child(row.child(label));
        }

        root.child(list)
    }
}

/// Opens a floating `WindowKind::PopUp` dropdown window outside the parent dialog's bounds.
pub fn open_popup_dropdown(
    spec: PopupDropdownSpec,
    on_outcome: impl FnOnce(PopupDropdownOutcome, &mut App) + 'static,
    cx: &mut App,
) -> Task<Result<PopupDropdownHandle, Arc<str>>> {
    let mut state = PopupDropdownState::new(spec.items, spec.selected)
        .with_filter_threshold(spec.filter_threshold);
    if let Some(initial_filter) = spec.initial_filter
        && state.filters()
    {
        state.set_filter(initial_filter);
    }

    let row_height = px(ThemeMetrics::CONTROL_HEIGHT);
    let max_item_width = spec
        .max_item_width
        .unwrap_or_else(|| state.max_item_width_estimate(8.5));
    let layout = PopupDropdownGeometry::place(
        spec.anchor_screen,
        state.items().len(),
        max_item_width,
        spec.screen,
        row_height,
        state.filters(),
    );
    state.ensure_highlighted_visible(layout.visible_rows);

    let host_spec = spec.host.map(|(host, anchor)| PopupWindowSpec {
        host,
        anchor,
        anchor_screen: spec.anchor_screen,
        screen: spec.screen,
        size: layout.bounds.size,
        side: match layout.side {
            PopupPlacementSide::Below => PopupSide::Below,
            PopupPlacementSide::Above => PopupSide::Above,
        },
        gap: px(0.0),
    });
    let options = popup_window_options(layout.bounds, host_spec.as_ref(), cx);
    let host_hold = host_spec.map(|spec| hold_host_open(spec.host, cx));

    let aria_label = spec.aria_label;
    let i18n = spec.i18n;
    let callback: PopupDropdownCallback = Box::new(on_outcome);
    let view_slot: Arc<Mutex<Option<Entity<PopupDropdownWindow>>>> = Arc::new(Mutex::new(None));
    let view_slot_init = Arc::clone(&view_slot);

    let opening = cx.open_window(options, move |window, cx| {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let entity = cx.new(move |cx| {
            let target_window_id = window.window_handle().window_id();
            close_on_focus_loss(window, cx, |this: &mut PopupDropdownWindow, window, cx| {
                this.dismiss(Some(window), cx);
            });
            cx.on_release(|this: &mut PopupDropdownWindow, cx| {
                release_global_occlusion(&mut this.occlusion_id, cx);
            })
            .detach();
            let close_entity = cx.weak_entity();
            let window_closed_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == target_window_id {
                    let _ = close_entity.update(cx, |this: &mut PopupDropdownWindow, cx| {
                        this.dismiss(None, cx);
                    });
                }
            });
            let win_entity = cx.weak_entity();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = win_entity.update(cx, |this: &mut PopupDropdownWindow, cx| {
                    this.dismiss(None, cx);
                });
                true
            });
            PopupDropdownWindow {
                state,
                layout,
                aria_label,
                i18n,
                focus_handle,
                occlusion_id: None,
                window_id: Some(target_window_id),
                on_outcome: Some(callback),
                resolved: false,
                wheel_rest: 0.0,
                _host_hold: host_hold,
                _window_closed_sub: window_closed_sub,
            }
        });
        *view_slot_init.lock().unwrap_or_else(|e| e.into_inner()) = Some(entity.clone());
        entity
    });

    cx.spawn(async move |_cx| {
        let window = opening
            .await
            .map_err(|err| Arc::<str>::from(format!("{err:#}")))?;
        let view = view_slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or_else(|| Arc::<str>::from("popup dropdown view missing"))?;
        Ok(PopupDropdownHandle {
            window,
            view,
            layout,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::whole_rows;

    #[test]
    fn a_touchpads_small_moves_add_up_to_rows() {
        let mut rest = 0.0;
        let moves = [0.25, 0.25, 0.25, 0.25, 0.5, -0.5, -0.75, -0.25, 3.0];
        let rows = moves.map(|rows| whole_rows(rows, &mut rest));
        assert_eq!(rows, [0, 0, 0, 1, 0, 0, 0, -1, 3]);
    }
}
