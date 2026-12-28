use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Window, accesskit,
    canvas, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState};
use hikari_document::Command;
use hikari_hss_session::HssBinding;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    ScrollBar, TextField, ToolButton, focus_as_tab, tab_focused, when_in_view,
};
use hikari_shell::font_checks::{FontFamiliesAnswered, FontFamilyChecksHandle};
use hikari_shell::{
    ActiveDocumentChanged, DocumentSessionChanged, DocumentSessionEntity, EmptyStateView,
    I18nEntity, LocaleChanged, LocaleDirectionExt as _, SettingsChanged, SettingsEntity,
    ShowFocusedContextMenu, TypeRole, UiFontStyled as _, WorkspaceEntity, active_theme,
    colour_to_rgba, panel_padding_px, program_direction,
};
use hikari_subtitle::StyleValues;
use hikari_tools::style_manager::{document_styles, set_document_styles};
use serde_json::json;

use crate::select_lines_dialog::select_lines_with_style;
use crate::style_manager_panel::STYLE_MANAGER_PANEL_NAME;
use crate::style_manager_window::StyleManagerEditing;
use crate::style_row::{
    RowData, RowMarks, StyleRowOptions, included_file_label, missing_font, style_row,
};
use crate::style_rows::StyleRows;
use crate::styles_panel_actions::MenuPlace;

const STEP_TOGGLE_MIN_WIDTH: f32 = 160.0;

pub struct StylesPanelView {
    focus_handle: FocusHandle,
    list_focus: FocusHandle,
    list_rows: StyleRows,
    workspace: Entity<WorkspaceEntity>,
    pub(crate) i18n: Entity<I18nEntity>,
    filter_input: Entity<InputState>,
    filter_placeholder: SharedString,
    filter_text: String,
    preview_text: String,
    pub(crate) rows: Vec<RowData>,
    pub(crate) available: bool,
    pub(crate) stepping: bool,
    pub(crate) more_bounds: Rc<Cell<Bounds<Pixels>>>,
    filter_row_width: Rc<Cell<f32>>,
    has_selected_lines: bool,
    active_line_style: Option<Vec<u8>>,
    chosen_at: Option<usize>,
    chosen_name: String,
    _session_sub: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for StylesPanelView {}

impl Focusable for StylesPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl StylesPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let list_focus = cx.focus_handle().tab_stop(true);
        let filter_placeholder =
            SharedString::from(i18n.read(cx).get("styles-filter").into_owned());
        let filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(filter_placeholder.clone()));
        let preview_text = settings
            .read(cx)
            .text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
        let mut subscriptions = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe(&settings, |this, entity, event: &SettingsChanged, cx| {
                if event.full_reload || event.changed_ids.contains(&ids::STYLES_PREVIEW_TEXT) {
                    let next = entity.read(cx).text(ids::STYLES_PREVIEW_TEXT, WindowId(0));
                    if this.preview_text != next {
                        this.preview_text = next;
                        cx.notify();
                    }
                }
            }),
            cx.subscribe(&workspace, |this, _, event: &ActiveDocumentChanged, cx| {
                this.attach_session(event.session.clone(), true, cx);
            }),
            cx.subscribe_in(
                &filter_input,
                window,
                |this, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let next = input.read(cx).value().to_string();
                        if this.filter_text != next {
                            this.filter_text = next;
                            cx.notify();
                        }
                    }
                },
            ),
            cx.observe_global::<StyleManagerEditing>(|_, cx| cx.notify()),
            cx.on_focus(&list_focus, window, |this, _window, cx| {
                if this.chosen_row().is_none()
                    && let Some(first) = this.shown_row_indices().into_iter().next()
                {
                    this.choose_row(first, cx);
                }
            }),
        ];
        if let Some(checks) = cx
            .try_global::<FontFamilyChecksHandle>()
            .map(|c| c.0.clone())
        {
            subscriptions.push(
                cx.subscribe(&checks, |this, _, _: &FontFamiliesAnswered, cx| {
                    this.reload(false, cx);
                }),
            );
        }
        let initial_session = workspace.read(cx).active_session_entity();
        let mut view = Self {
            focus_handle,
            list_focus,
            list_rows: StyleRows::default(),
            workspace,
            i18n,
            filter_input,
            filter_placeholder,
            filter_text: String::new(),
            preview_text,
            rows: Vec::new(),
            available: false,
            stepping: false,
            more_bounds: Rc::default(),
            filter_row_width: Rc::default(),
            has_selected_lines: false,
            active_line_style: None,
            chosen_at: None,
            chosen_name: String::new(),
            _session_sub: None,
            _subscriptions: subscriptions,
        };
        view.attach_session(initial_session, true, cx);
        view
    }

    pub fn can_apply(&self) -> bool {
        self.chosen_row().is_some()
            && !self.chosen_name.trim().is_empty()
            && self.available
            && self.has_selected_lines
    }

    pub fn chosen_row(&self) -> Option<usize> {
        self.chosen_at.filter(|&row| {
            self.rows.get(row).is_some_and(|entry| {
                filter_matches(
                    &String::from_utf8_lossy(&entry.style.name),
                    &self.filter_text,
                )
            })
        })
    }

    pub fn apply_chosen(&mut self, cx: &mut Context<Self>) {
        if !self.can_apply() {
            return;
        }
        let Some(row) = self.chosen_row() else {
            return;
        };
        let Some(entry) = self.rows.get(row) else {
            return;
        };
        let style_bytes = entry.style.name.clone();
        if style_bytes.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        let Some(session_entity) = self.active_session(cx) else {
            return;
        };
        session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let ids = session.selection().selected.clone();
                if ids.is_empty() {
                    return;
                }
                let rev = session.revision();
                let target_ids = ids.clone();
                let _ = session.run_on_unlocked(Command::new(
                    "Apply style",
                    rev,
                    ids,
                    false,
                    move |doc| {
                        doc.update_lines(|line| {
                            if !target_ids.contains(&line.id) {
                                return None;
                            }
                            let mut next = (**line).clone();
                            next.style = style_bytes.clone().into();
                            Some(next.into())
                        }) > 0
                    },
                ));
            });
        });
        self.reload(false, cx);
    }

    pub fn remove_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.chosen_row() else {
            return;
        };
        let Some(session_entity) = self.active_session(cx) else {
            return;
        };
        let Some(current) = document_styles(session_entity.read(cx).session()) else {
            return;
        };
        if row >= current.len() {
            return;
        }
        let (kept, origin): (Vec<StyleValues>, Vec<Option<usize>>) = current
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i != row)
            .map(|(i, s)| (s, Some(i)))
            .unzip();
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |s| set_document_styles(s, &kept, &origin, None, None))
        });
        self.reload(false, cx);
    }

    pub fn select_lines_with_chosen(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.chosen_row() else {
            return;
        };
        let Some(entry) = self.rows.get(row) else {
            return;
        };
        let Some(document) = self.workspace.read(cx).active_document() else {
            return;
        };
        select_lines_with_style(document, &entry.style.name, cx);
        self.reload(false, cx);
    }

    pub(crate) fn t(&self, key: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(key).into_owned())
    }

    pub(crate) fn active_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        self.workspace.read(cx).active_session_entity()
    }

    fn attach_session(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        retargeted: bool,
        cx: &mut Context<Self>,
    ) {
        self._session_sub = session.as_ref().map(|entity| {
            cx.subscribe(entity, |this, _, event: &DocumentSessionChanged, cx| {
                if event.diff.document || event.diff.selection || event.diff.draft {
                    this.reload(false, cx);
                }
            })
        });
        self.reload(retargeted, cx);
    }

    fn reload(&mut self, retargeted: bool, cx: &mut Context<Self>) {
        let prev_len = self.rows.len();
        let (next_rows, available, has_selected_lines, active_line_style) =
            match self.active_session(cx) {
                Some(session_entity) => {
                    let (styles, counts, included_files, has_selected, active_style) = {
                        let session = session_entity.read(cx).session();
                        let styles = document_styles(session);
                        let mut counts: HashMap<Vec<u8>, usize> = HashMap::new();
                        let mut included_files: HashMap<Vec<u8>, String> = HashMap::new();
                        if let Some(ref list) = styles {
                            for line in session.document().lines() {
                                *counts.entry(line.style.to_vec()).or_default() += 1;
                            }
                            if let Some(binding) = HssBinding::of(session.document()) {
                                for style in list {
                                    if let Some(file) =
                                        binding.included_style_file(session.document(), &style.name)
                                    {
                                        included_files
                                            .insert(style.name.clone(), included_file_label(file));
                                    }
                                }
                            }
                        }
                        let selection = session.selection();
                        let has_selected = !selection.selected.is_empty();
                        let active_style = selection
                            .active
                            .and_then(|id| session.document().line(id))
                            .map(|line| line.style.to_vec());
                        (styles, counts, included_files, has_selected, active_style)
                    };
                    match styles {
                        Some(styles) => {
                            let rows = styles
                                .into_iter()
                                .map(|style| RowData {
                                    lines: Some(counts.get(&style.name).copied().unwrap_or(0)),
                                    missing: missing_font(&style, cx),
                                    missing_extra_font: None,
                                    cloud_fonts: Vec::new(),
                                    included_from: included_files.get(&style.name).cloned(),
                                    style,
                                })
                                .collect();
                            (rows, true, has_selected, active_style)
                        }
                        None => (Vec::new(), false, has_selected, active_style),
                    }
                }
                None => (Vec::new(), false, false, None),
            };

        let next_names: Vec<String> = next_rows
            .iter()
            .map(|r| String::from_utf8_lossy(&r.style.name).into_owned())
            .collect();
        let active_style_name = active_line_style
            .as_deref()
            .map(|b| String::from_utf8_lossy(b).into_owned());
        let (chosen_at, chosen_name) = retarget_choice(
            retargeted,
            prev_len,
            &self.chosen_name,
            self.chosen_at,
            &next_names,
            active_style_name.as_deref(),
        );
        self.rows = next_rows;
        self.available = available;
        self.has_selected_lines = has_selected_lines;
        self.active_line_style = active_line_style;
        self.chosen_at = chosen_at;
        self.chosen_name = chosen_name;
        cx.notify();
    }

    fn shown_row_indices(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                filter_matches(&String::from_utf8_lossy(&row.style.name), &self.filter_text)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn choose_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.rows.get(row) {
            self.chosen_at = Some(row);
            self.chosen_name = String::from_utf8_lossy(&entry.style.name).into_owned();
            cx.notify();
        }
    }

    pub(crate) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_text.clear();
        self.filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn append_to_filter(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.filter_input.read(cx).value().to_string();
        next.push_str(text);
        self.filter_text = next.clone();
        self.filter_input
            .update(cx, |input, cx| input.set_value(next, window, cx));
        let focus = self.filter_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn focus_list_from_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_row_indices();
        if shown.is_empty() {
            return;
        }
        if self.chosen_row().is_none() {
            self.choose_row(shown[0], cx);
        }
        focus_as_tab(&self.list_focus, window, cx);
        cx.notify();
    }

    fn handle_filter_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        match ks.key.as_str() {
            "down" if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform => {
                self.focus_list_from_keyboard(window, cx);
                cx.stop_propagation();
            }
            "escape" if !self.filter_text.is_empty() => {
                self.clear_filter(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn handle_list_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let shown = self.shown_row_indices();
        match ks.key.as_str() {
            "enter" => {
                if self.stepping && ks.modifiers.shift {
                    self.step_back(cx);
                } else {
                    self.apply_from_list(window, cx);
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.can_change(cx) {
                    self.remove_chosen(cx);
                }
                cx.stop_propagation();
            }
            "home" => {
                if let Some(&first) = shown.first() {
                    self.choose_row(first, cx);
                    self.list_rows.reveal(0);
                }
                cx.stop_propagation();
            }
            "end" => {
                if let Some(&last) = shown.last() {
                    self.choose_row(last, cx);
                    self.list_rows.reveal(shown.len() - 1);
                }
                cx.stop_propagation();
            }
            "up" => {
                if !shown.is_empty() {
                    let current_vis = self
                        .chosen_at
                        .and_then(|row| shown.iter().position(|&r| r == row));
                    let next_vis = current_vis.map_or(0, |i| i.saturating_sub(1));
                    self.choose_row(shown[next_vis], cx);
                    self.list_rows.reveal(next_vis);
                }
                cx.stop_propagation();
            }
            "down" => {
                if !shown.is_empty() {
                    let current_vis = self
                        .chosen_at
                        .and_then(|row| shown.iter().position(|&r| r == row));
                    let next_vis = current_vis.map_or(0, |i| (i + 1).min(shown.len() - 1));
                    self.choose_row(shown[next_vis], cx);
                    self.list_rows.reveal(next_vis);
                }
                cx.stop_propagation();
            }
            _ if !ks.modifiers.control
                && !ks.modifiers.alt
                && !ks.modifiers.platform
                && !ks.modifiers.function =>
            {
                if let Some(ch) = ks
                    .key_char
                    .as_deref()
                    .filter(|t| !t.trim().is_empty() && !t.chars().any(char::is_control))
                {
                    self.append_to_filter(ch, window, cx);
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }
}

fn filter_matches(name: &str, filter: &str) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty() || name.to_lowercase().contains(&needle)
}

fn retarget_choice(
    retargeted: bool,
    prev_len: usize,
    prev_name: &str,
    prev_at: Option<usize>,
    next_names: &[String],
    active_line_style: Option<&str>,
) -> (Option<usize>, String) {
    let mut name = prev_name.to_owned();
    let mut at = prev_at;

    if !retargeted
        && !next_names.iter().any(|n| n.as_str() == name.as_str())
        && let Some(idx) = at
        && idx < next_names.len()
        && next_names.len() == prev_len
    {
        name = next_names[idx].clone();
    } else if !next_names.iter().any(|n| n.as_str() == name.as_str()) {
        name = active_line_style
            .filter(|&s| next_names.iter().any(|n| n.as_str() == s))
            .map(str::to_owned)
            .or_else(|| next_names.first().cloned())
            .unwrap_or_default();
        at = None;
    }

    if at.and_then(|i| next_names.get(i)).map(String::as_str) != Some(name.as_str()) {
        at = next_names.iter().position(|n| n.as_str() == name.as_str());
    }
    if at.is_none() {
        name.clear();
    }
    (at, name)
}

impl BasePanel for StylesPanelView {
    fn panel_name(&self) -> &'static str {
        STYLE_MANAGER_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(STYLE_MANAGER_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "count": self.rows.len(),
            "chosen": self.chosen_row(),
        }));
        state
    }
}

impl Panel for StylesPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("styles-styles").into_owned())
    }

    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        Some(self.header_tools(cx))
    }
}

impl StylesPanelView {
    fn render_row(
        &self,
        vis_index: usize,
        row_index: usize,
        keyboard_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(row) = self.rows.get(row_index) else {
            return div().into_any_element();
        };
        let chosen = self.chosen_at == Some(row_index);
        let marks = RowMarks {
            chosen,
            unapplied: false,
            marked: self.active_line_style.as_deref() == Some(row.style.name.as_slice()),
            focused: chosen && keyboard_focus,
        };
        let on_click = cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.choose_row(row_index, cx);
            window.focus(&this.list_focus, cx);
            if event.click_count() >= 2 {
                this.apply_from_list(window, cx);
            }
        });
        let on_menu = cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.choose_row(row_index, cx);
            window.focus(&this.list_focus, cx);
            this.open_row_menu(MenuPlace::Pointer(event.position), window, cx);
        });
        let element = style_row(
            StyleRowOptions {
                id: SharedString::from(format!("stylesRow{vis_index}")),
                row,
                marks,
                sample: &self.preview_text,
                trailing_count: false,
                i18n: &self.i18n,
            },
            on_click,
            window,
            cx,
        );
        div()
            .w_full()
            .on_mouse_down(MouseButton::Right, on_menu)
            .child(element)
            .into_any_element()
    }
}

impl Render for StylesPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        let placeholder = self.t("styles-filter", cx);
        if self.filter_placeholder != placeholder {
            self.filter_placeholder = placeholder.clone();
            self.filter_input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }

        let theme = active_theme(cx);
        let roles = theme.roles;
        let toolbar_divider = colour_to_rgba(roles.line().with_alpha(
            if theme.theme_type.is_high_contrast() {
                255
            } else {
                160
            },
        ));
        let width = self.filter_row_width.clone();
        let filter_row = div()
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .px(px(2.0))
            .pb(px(6.0))
            .border_b_1()
            .border_color(toolbar_divider)
            .child(
                canvas(
                    move |bounds, window, _| {
                        let next = f32::from(bounds.size.width);
                        let before = width.replace(next);
                        if (before >= STEP_TOGGLE_MIN_WIDTH) != (next >= STEP_TOGGLE_MIN_WIDTH) {
                            window.redraw_before_present();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .capture_key_down(cx.listener(Self::handle_filter_key_down))
                    .child(
                        TextField::new("stylesFilter", &self.filter_input)
                            .aria_label(self.t("styles-filter-styles", cx)),
                    ),
            )
            .when(
                self.filter_row_width.get() >= STEP_TOGGLE_MIN_WIDTH,
                |row| {
                    row.child(
                        ToolButton::new(
                            "stylesStep",
                            "style-apply",
                            self.t("styles-step-through-lines", cx),
                        )
                        .side(24.0)
                        .tip(self.t("styles-step-through-lines-enter-applies", cx))
                        .checked(self.stepping)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.stepping = !this.stepping;
                            cx.notify();
                        })),
                    )
                },
            );

        let shown = self.shown_row_indices();
        let root = div()
            .id("stylesPanel")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .p(panel_padding_px())
            .gap(px(6.0))
            .ui_font(cx)
            .text_align_for(dir)
            .bg(colour_to_rgba(roles.field()))
            .text_color(colour_to_rgba(roles.text()))
            .child(filter_row);

        if shown.is_empty() {
            let empty_key = if !self.available {
                "styles-no-styles-the-file-has"
            } else if self.rows.is_empty() {
                "styles-no-styles"
            } else {
                "styles-no-matching-styles"
            };
            return root.child(
                div()
                    .id("stylesEmpty")
                    .flex_1()
                    .min_h(px(0.0))
                    .child(EmptyStateView::new(self.t(empty_key, cx)).with_icon("styles")),
            );
        }

        let keyboard_focus = tab_focused(&self.list_focus, window, cx);
        let names = shown.iter().map(|&row| self.rows[row].style.name.clone());
        let names = names.collect();
        let render_row = cx.processor(move |this, at: usize, window, cx| {
            this.render_row(at, shown[at], keyboard_focus, window, cx)
        });
        let rows = self.list_rows.draw(names, window, render_row);

        let list_state = self.list_rows.list();
        let overflows = f32::from(list_state.max_offset_for_scrollbar().y) > 0.5;
        let scroll_watch = {
            let list_state = list_state.clone();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let now_overflows = f32::from(list_state.max_offset_for_scrollbar().y) > 0.5;
                    if now_overflows != overflows {
                        window.redraw_before_present();
                    }
                },
            )
            .absolute()
            .size_0()
        };
        let list_label = self.t("styles-styles", cx);
        let scroll_bar = ScrollBar::vertical("stylesScrollBar", list_state).always_on();
        let list = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .child(
                div()
                    .id("stylesList")
                    .track_focus(&self.list_focus)
                    .role(accesskit::Role::List)
                    .aria_label(list_label)
                    .size_full()
                    .on_key_down(cx.listener(Self::handle_list_key_down))
                    .on_action(cx.listener(|this, _: &ShowFocusedContextMenu, window, cx| {
                        let at = this.chosen_row().and_then(|row| {
                            let shown = this.shown_row_indices();
                            shown.iter().position(|&other| other == row)
                        });
                        let Some(at) = at else {
                            return;
                        };
                        let panel = cx.entity().downgrade();
                        when_in_view(
                            this.list_rows.list(),
                            at,
                            window,
                            cx,
                            move |bounds, window, cx| {
                                let _ = panel.update(cx, |this, cx| {
                                    this.open_row_menu(MenuPlace::Below(bounds), window, cx);
                                });
                            },
                        );
                    }))
                    .child(rows),
            )
            .child(scroll_watch)
            .when(overflows, |d| d.child(scroll_bar.at_edge()));

        root.child(list).children(self.step_foot(cx).map(|foot| {
            div()
                .id("stylesStepFoot")
                .flex_none()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .type_role(TypeRole::SMALL, cx)
                .text_color(colour_to_rgba(roles.muted()))
                .child(foot)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{filter_matches, retarget_choice};

    #[test]
    fn filter_and_choice_retarget_follow_qt_final_rules() {
        assert!(filter_matches("SignTop", "   "));
        assert!(filter_matches("SignTop", "  sign "));
        assert!(filter_matches("ÜberTitle", "über"));
        assert!(!filter_matches("Default", "sign"));

        let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();

        assert_eq!(
            retarget_choice(
                true,
                0,
                "",
                None,
                &names(&["Default", "Sign"]),
                Some("Sign")
            ),
            (Some(1), "Sign".to_owned())
        );
        assert_eq!(
            retarget_choice(
                true,
                0,
                "",
                None,
                &names(&["Default", "Sign"]),
                Some("Missing")
            ),
            (Some(0), "Default".to_owned())
        );
        assert_eq!(
            retarget_choice(
                false,
                2,
                "Sign",
                Some(1),
                &names(&["Default", "SignRenamed"]),
                Some("Default")
            ),
            (Some(1), "SignRenamed".to_owned())
        );
        assert_eq!(
            retarget_choice(
                false,
                2,
                "Default",
                Some(1),
                &names(&["Default", "Default"]),
                Some("Default")
            ),
            (Some(1), "Default".to_owned())
        );
        assert_eq!(
            retarget_choice(
                false,
                2,
                "Default",
                Some(1),
                &names(&["Default"]),
                Some("Default")
            ),
            (Some(0), "Default".to_owned())
        );
        assert_eq!(
            retarget_choice(
                false,
                2,
                "Sign",
                Some(1),
                &names(&["Default"]),
                Some("Default")
            ),
            (Some(0), "Default".to_owned())
        );
        assert_eq!(
            retarget_choice(false, 1, "Default", Some(0), &names(&[]), None),
            (None, String::new())
        );
    }
}
