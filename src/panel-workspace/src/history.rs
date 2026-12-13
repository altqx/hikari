use gpui::{
    Context, FocusHandle, Focusable, KeyDownEvent, Render, SharedString, Window, div, prelude::*,
    px,
};
use hikari_document::{DocumentSession, HistoryStep};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{active_theme, colour_to_rgba, panel_padding_px};
use hikari_theme::{BuiltinTheme, Colour, ResolvedTheme, ThemePicks, builtin_resolved};

pub const PANEL_HISTORY: &str = "History";

/// Keyboard focus target shared between the History panel and the subtitle Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryFocusTarget {
    Grid,
    HistoryList,
    HistoryPanel,
}

/// Keyboard input routed to `HistoryPanelController`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryKey {
    Up,
    Down,
    Home,
    End,
    Return,
    Escape,
    CtrlShiftH,
}

/// One formatted row presented by the History panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRow {
    pub index: usize,
    pub name: String,
    pub display_label: String,
    pub touched: String,
    pub is_current: bool,
    pub is_saved: bool,
}

/// One open document tracked by `HistoryPanelController`.
pub struct HistoryTabDocument {
    pub title: String,
    pub session: DocumentSession,
}

/// Coordinates the History panel across open tabs: step list formatting, touched-line
/// summaries, jumping between steps, undo-to-last-save, focus handoff, and theme contrast.
pub struct HistoryPanelController {
    i18n: I18n,
    tabs: Vec<HistoryTabDocument>,
    active_tab: usize,
    panel_visible: bool,
    selected_index: usize,
    focus: HistoryFocusTarget,
    theme: BuiltinTheme,
}

impl HistoryPanelController {
    pub fn new(i18n: I18n) -> Self {
        Self {
            i18n,
            tabs: Vec::new(),
            active_tab: 0,
            panel_visible: false,
            selected_index: 0,
            focus: HistoryFocusTarget::Grid,
            theme: BuiltinTheme::Dark,
        }
    }

    pub fn open_tab(&mut self, title: impl Into<String>, session: DocumentSession) -> usize {
        let idx = self.tabs.len();
        self.tabs.push(HistoryTabDocument {
            title: title.into(),
            session,
        });
        self.select_tab(idx);
        idx
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        self.active_tab = index;
        self.selected_index = self.tabs[index].session.history_cursor();
        true
    }

    pub fn current_tab(&self) -> usize {
        self.active_tab
    }

    pub fn active_session(&self) -> Option<&DocumentSession> {
        self.tabs.get(self.active_tab).map(|tab| &tab.session)
    }

    pub fn active_session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.tabs
            .get_mut(self.active_tab)
            .map(|tab| &mut tab.session)
    }

    pub fn panel_visible(&self) -> bool {
        self.panel_visible
    }

    pub fn show_history(&mut self) {
        self.panel_visible = true;
        if let Some(session) = self.active_session() {
            self.selected_index = session.history_cursor();
        } else {
            self.selected_index = 0;
        }
        self.focus = HistoryFocusTarget::HistoryList;
    }

    pub fn hide_history(&mut self) {
        self.panel_visible = false;
        self.focus = HistoryFocusTarget::Grid;
    }

    pub fn focus(&self) -> HistoryFocusTarget {
        self.focus
    }

    pub fn set_focus(&mut self, target: HistoryFocusTarget) {
        self.focus = target;
    }

    pub fn theme(&self) -> BuiltinTheme {
        self.theme
    }

    pub fn set_theme(&mut self, theme: BuiltinTheme) {
        self.theme = theme;
    }

    pub fn panel_title(&self) -> String {
        self.i18n.get("main-window-history-ad218f7e").into_owned()
    }

    pub fn go_button_label(&self) -> String {
        self.i18n.get("main-window-go-to-step").into_owned()
    }

    pub fn document_label(&self) -> String {
        self.tabs
            .get(self.active_tab)
            .map(|tab| tab.title.clone())
            .unwrap_or_default()
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn set_selected_index(&mut self, index: usize) {
        let count = self.history_size();
        if count > 0 {
            self.selected_index = index.min(count - 1);
        }
    }

    pub fn history_size(&self) -> usize {
        self.active_session()
            .map_or(0, DocumentSession::history_size)
    }

    pub fn history_cursor(&self) -> usize {
        self.active_session()
            .map_or(0, DocumentSession::history_cursor)
    }

    pub fn can_go(&self) -> bool {
        self.active_session()
            .is_some_and(|session| self.selected_index != session.history_cursor())
    }

    pub fn click_go(&mut self) -> bool {
        let target = self.selected_index;
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        if target == session.history_cursor() {
            return false;
        }
        session.go_to(target)
    }

    pub fn can_undo_to_last_save(&self) -> bool {
        self.active_session().is_some_and(|session| {
            session
                .saved_step()
                .is_some_and(|saved| saved != session.history_cursor())
        })
    }

    pub fn undo_to_last_save(&mut self) -> bool {
        let Some(saved) = self.active_session().and_then(DocumentSession::saved_step) else {
            return false;
        };
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        if saved == session.history_cursor() {
            return false;
        }
        let moved = session.go_to(saved);
        if moved {
            self.selected_index = session.history_cursor();
        }
        moved
    }

    pub fn undo(&mut self) -> bool {
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        let moved = session.undo();
        if moved {
            self.selected_index = session.history_cursor();
        }
        moved
    }

    pub fn redo(&mut self) -> bool {
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        let moved = session.redo();
        if moved {
            self.selected_index = session.history_cursor();
        }
        moved
    }

    pub fn dirty(&self) -> bool {
        self.active_session().is_some_and(DocumentSession::is_dirty)
    }

    pub fn step_count_text(&self) -> String {
        let count = self.history_size();
        if count == 1 {
            return self
                .i18n
                .get("main-window-1-step-steps-after-the")
                .into_owned();
        }
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        self.i18n
            .format("main-window-steps-steps-after-the-current", &args)
    }

    pub fn rows(&self) -> Vec<HistoryRow> {
        let Some(session) = self.active_session() else {
            return Vec::new();
        };
        let cursor = session.history_cursor();
        let saved = session.saved_step();
        session
            .history_steps()
            .into_iter()
            .enumerate()
            .map(|(index, step)| {
                self.format_row(index, &step, index == cursor, saved == Some(index))
            })
            .collect()
    }

    pub fn shown_touched_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self
            .rows()
            .into_iter()
            .filter_map(|row| (!row.touched.is_empty()).then_some(row.touched))
            .collect();
        labels.sort();
        labels
    }

    pub fn handle_key(&mut self, key: HistoryKey) {
        match key {
            HistoryKey::CtrlShiftH => {
                if self.panel_visible {
                    self.hide_history();
                } else {
                    self.show_history();
                }
            }
            HistoryKey::Up => {
                if self.focus == HistoryFocusTarget::HistoryList {
                    self.selected_index = self.selected_index.saturating_sub(1);
                }
            }
            HistoryKey::Down => {
                if self.focus == HistoryFocusTarget::HistoryList {
                    let count = self.history_size();
                    if self.selected_index + 1 < count {
                        self.selected_index += 1;
                    }
                }
            }
            HistoryKey::Home => {
                if self.focus == HistoryFocusTarget::HistoryList {
                    self.selected_index = 0;
                }
            }
            HistoryKey::End => {
                if self.focus == HistoryFocusTarget::HistoryList {
                    let count = self.history_size();
                    if count > 0 {
                        self.selected_index = count - 1;
                    }
                }
            }
            HistoryKey::Return => {
                if self.focus == HistoryFocusTarget::HistoryList && self.can_go() {
                    let _ = self.click_go();
                }
            }
            HistoryKey::Escape => {
                if self.focus != HistoryFocusTarget::Grid {
                    self.focus = HistoryFocusTarget::Grid;
                }
            }
        }
    }

    fn format_row(
        &self,
        index: usize,
        step: &HistoryStep,
        is_current: bool,
        is_saved: bool,
    ) -> HistoryRow {
        let name = String::from_utf8_lossy(&step.name).into_owned();
        let display_label = if index > 0 && step.active_row > 0 {
            let mut args = FluentArgs::new();
            args.set("arg1", name.as_str());
            args.set("arg2", step.active_row as i64);
            self.i18n.format("editor-active-line", &args)
        } else {
            name.clone()
        };
        let touched = format_touched_lines(&self.i18n, step);
        HistoryRow {
            index,
            name,
            display_label,
            touched,
            is_current,
            is_saved,
        }
    }
}

/// Formats `step.touched` using Fluent keys (`line N` / `N lines`, or empty for 0 lines).
pub fn format_touched_lines(i18n: &I18n, step: &HistoryStep) -> String {
    match step.touched.lines {
        0 => String::new(),
        1 => {
            let mut args = FluentArgs::new();
            args.set("arg1", step.touched.row as i64);
            i18n.format("main-window-line", &args)
        }
        count => {
            let mut args = FluentArgs::new();
            args.set("count", count as i64);
            i18n.format("main-window-lines", &args)
        }
    }
}

/// Chooses the foreground colour for a history row's touched-line label, ensuring WCAG AA
/// contrast (>= 4.5:1) against `theme.roles.select()` on the current row.
pub fn history_touched_label_colour(theme: &ResolvedTheme, is_current: bool) -> Colour {
    if !is_current {
        return theme.roles.muted();
    }
    let bg = theme.roles.select();
    let candidates = [
        theme.roles.text(),
        theme.roles.on_accent(),
        Colour::from_rgb(0xFF, 0xFF, 0xFF),
        Colour::from_rgb(0x00, 0x00, 0x00),
    ];
    for candidate in candidates {
        if candidate.contrast_ratio(bg) >= 4.5 {
            return candidate;
        }
    }
    theme.roles.text()
}

/// Returns the resolved built-in theme used to check contrast for `theme`.
pub fn resolved_history_theme(theme: BuiltinTheme) -> ResolvedTheme {
    builtin_resolved(theme, &ThemePicks::default())
}

/// GPUI view rendering the History panel step list, touched-line badges, and Go to step button.
pub struct HistoryPanelView {
    controller: HistoryPanelController,
    focus_handle: FocusHandle,
}

impl HistoryPanelView {
    pub fn new(controller: HistoryPanelController, cx: &mut Context<Self>) -> Self {
        Self {
            controller,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &HistoryPanelController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut HistoryPanelController {
        &mut self.controller
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = match event.keystroke.key.as_str() {
            "up" => Some(HistoryKey::Up),
            "down" => Some(HistoryKey::Down),
            "home" => Some(HistoryKey::Home),
            "end" => Some(HistoryKey::End),
            "enter" => Some(HistoryKey::Return),
            "escape" => Some(HistoryKey::Escape),
            _ => None,
        };
        if let Some(mapped) = key {
            self.controller.handle_key(mapped);
            cx.notify();
        }
    }
}

impl Focusable for HistoryPanelView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for HistoryPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let fg = colour_to_rgba(theme.roles.text());
        let muted = colour_to_rgba(theme.roles.muted());
        let select_bg = colour_to_rgba(theme.roles.select());
        let pad = panel_padding_px();

        let title = SharedString::from(self.controller.panel_title());
        let count_text = SharedString::from(self.controller.step_count_text());
        let doc_label = SharedString::from(self.controller.document_label());
        let go_label = SharedString::from(self.controller.go_button_label());
        let rows = self.controller.rows();
        let selected = self.controller.selected_index();

        let mut list = div()
            .id("history-step-list")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll();

        for row in rows {
            let row_bg = if row.is_current || row.index == selected {
                select_bg
            } else {
                bg
            };
            let touched_fg = colour_to_rgba(history_touched_label_colour(&theme, row.is_current));
            let label = SharedString::from(row.display_label);
            let touched = SharedString::from(row.touched);
            let mut item = div()
                .flex()
                .flex_row()
                .justify_between()
                .px(px(8.0))
                .py(px(4.0))
                .bg(row_bg)
                .child(div().text_color(fg).child(label));
            if !touched.is_empty() {
                item = item.child(div().text_color(touched_fg).child(touched));
            }
            list = list.child(item);
        }

        div()
            .id("history-panel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .p(pad)
            .bg(bg)
            .text_color(fg)
            .child(div().child(title))
            .child(div().text_color(muted).child(doc_label))
            .child(div().text_color(muted).child(count_text))
            .child(list)
            .child(div().text_color(fg).child(go_label))
    }
}
