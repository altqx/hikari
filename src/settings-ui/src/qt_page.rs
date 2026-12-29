use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    TextAlign, Window, accesskit, canvas, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{Sizable as _, Size};
use hikari_i18n::FluentArgs;
use hikari_settings::{
    OptionsControl, SettingType, SettingValue, WindowId, catalogue_label, catalogue_section_title,
    find_options_binding, find_setting, ids,
};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, FieldLook, ToolButton, field_frame, icon_element,
    label_height, paint_chevron, rgba, spin_box_height, tab_focused, with_tooltip,
};
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, SettingsTab, active_theme, program_direction,
    spelling_choices, with_text_menu,
};
use hikari_theme::{Colour, IconBridge, UiFont};

use crate::catalogue_text;
use crate::column::SECTION_TOP;
use crate::control_specs::{ChoiceLabel, NumberSpec, choice_labels, number_spec};
use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::renderers::{renderer_label, subtitle_renderers};
use crate::sidebar::{
    SIDEBAR_ACTIVE_PILL_INSET_Y_PX, SIDEBAR_ACTIVE_PILL_WIDTH_PX, SIDEBAR_CHEVRON_GAP_PX,
    SIDEBAR_CHEVRON_WIDTH_PX, SIDEBAR_ICON_WIDTH_PX, SIDEBAR_ROW_HEIGHT_PX, SIDEBAR_ROW_INSET_X_PX,
    SIDEBAR_ROW_PAD_X_PX, SIDEBAR_ROW_RADIUS_PX, SIDEBAR_WIDTH_PX, SidebarEntryKind,
};

const TREE_ROW_SPACING: f32 = 2.0;
const TREE_GROUP_GAP: f32 = 6.0;
const TREE_PADDING: f32 = 8.0;
const PLUGINS_PAGE: &str = "plugins";
const BODY_TEXT_FALLBACK_PX: f32 = 13.33;
const TAB_TEXT_SHOWN_WHEN_UNSET: i64 = 40;
pub(crate) const NOTE_TEXT: f32 = 12.0;
pub(crate) const HEADING_TEXT: f32 = 18.0;
pub(crate) const SECTION_CARD_RADIUS: f32 = 8.0;
pub(crate) const ROW_PAD_X: f32 = 16.0;
pub(crate) const ROW_PAD_Y: f32 = 12.0;
pub(crate) const FIELD_TEXT_INSET: f32 = 7.0;
pub(crate) const TEXT_FIELD_WIDTH: f32 = 260.0;
const NUMBER_WIDTH: f32 = 120.0;

pub(crate) fn section_card_bg(c: &ControlColours) -> Colour {
    if c.high_contrast {
        c.panel
    } else if c.dark {
        c.raised.with_alpha(0x70).composite(c.panel)
    } else {
        c.raised.with_alpha(0x5A).composite(c.panel)
    }
}

pub(crate) fn section_card(c: &ControlColours) -> Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(SECTION_CARD_RADIUS))
        .bg(rgba(section_card_bg(c)))
        .border_1()
        .border_color(rgba(c.line))
        .overflow_hidden()
}

pub(crate) fn card_divider(c: &ControlColours) -> Div {
    div().h(px(1.0)).w_full().bg(rgba(c.line))
}

pub(crate) fn divided_card_rows(items: Vec<AnyElement>, c: &ControlColours) -> AnyElement {
    let mut column = div().flex().flex_col().w_full();
    for (idx, item) in items.into_iter().enumerate() {
        if idx > 0 {
            column = column.child(card_divider(c));
        }
        column = column.child(item);
    }
    column.into_any_element()
}

pub(crate) fn card_note_block(content: Div) -> AnyElement {
    div()
        .px(px(ROW_PAD_X))
        .py(px(10.0))
        .child(content)
        .into_any_element()
}

pub(crate) fn modified_badge(label: SharedString, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let fill = active_theme(cx).tint_fill(c.accent, 0.14);
    let border = if c.high_contrast {
        c.accent
    } else {
        c.accent.with_alpha(0x55)
    };
    div()
        .h(px(20.0))
        .px(px(7.0))
        .rounded(px(10.0))
        .flex()
        .items_center()
        .flex_shrink_0()
        .bg(rgba(fill))
        .border_1()
        .border_color(rgba(border))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgba(c.accent))
        .child(label)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputKind {
    Number(NumberSpec),
    Percent,
    Text,
}

/// What a row draws around its controls.
pub(crate) struct RowFrame {
    pub(crate) key: String,
    pub(crate) label: SharedString,
    pub(crate) note: SharedString,
    /// The settings "Changed" and its reset button stand for.
    pub(crate) settings: Vec<String>,
    /// A check box in the label's place.
    pub(crate) inline: Option<AnyElement>,
    pub(crate) under: Vec<AnyElement>,
}

impl RowFrame {
    pub(crate) fn plain(key: impl Into<String>, label: SharedString) -> Self {
        Self {
            key: key.into(),
            label,
            note: SharedString::default(),
            settings: Vec::new(),
            inline: None,
            under: Vec::new(),
        }
    }
}

pub(crate) enum RowControl {
    Check,
    Number(NumberSpec),
    Percent,
    Choice {
        items: Vec<SharedString>,
        values: Option<Vec<String>>,
    },
    Text,
    OutputDevice,
    Value,
}

fn label_text(
    label: &ChoiceLabel,
    cx: &App,
    i18n: &Entity<hikari_shell::I18nEntity>,
) -> SharedString {
    match label {
        ChoiceLabel::Ftl(id) => i18n.read(cx).get(id).into_owned().into(),
        ChoiceLabel::Literal(text) => SharedString::new_static(text),
    }
}

pub(crate) type SaveTyped =
    Rc<dyn Fn(&mut SettingsPanelView, &str, &mut Context<SettingsPanelView>)>;

pub(crate) struct RowInput {
    pub(crate) field: Entity<InputState>,
    shown: Option<String>,
    /// The text when the field got the focus, for fields where Escape puts it back.
    pub(crate) before: Option<SharedString>,
    pub(crate) save: SaveTyped,
}

impl RowInput {
    pub(crate) fn typed(&self, cx: &App) -> SharedString {
        self.field.read(cx).value()
    }

    pub(crate) fn new(field: &Entity<InputState>, shown: &str, save: SaveTyped) -> Self {
        Self {
            field: field.clone(),
            shown: Some(shown.to_owned()),
            before: None,
            save,
        }
    }

    pub(crate) fn unsaved(&self, cx: &App) -> Option<(SaveTyped, SharedString)> {
        let typed = self.typed(cx);
        let shown = self.shown.as_deref()?;
        (typed.as_ref() != shown).then(|| (Rc::clone(&self.save), typed))
    }
}

impl SettingsPanelView {
    fn row_control(&self, row: &VisibleSettingRow, cx: &App) -> RowControl {
        let binding = find_options_binding(&row.id);
        if let Some(labels) = choice_labels(&row.id) {
            let items = labels
                .iter()
                .map(|l| label_text(l, cx, &self.i18n))
                .collect();
            return RowControl::Choice {
                items,
                values: None,
            };
        }
        if let Some(spec) = number_spec(&row.id) {
            return RowControl::Number(spec);
        }
        if row.id == ids::EXPORT_FORMAT {
            let i18n = self.i18n.read(cx);
            let (values, items) = crate::project_pages::EXPORT_FORMATS
                .iter()
                .map(|(value, label)| {
                    let shown: SharedString = if label.contains('-') && !label.contains(' ') {
                        i18n.get(label).into_owned().into()
                    } else {
                        SharedString::new_static(label)
                    };
                    ((*value).to_owned(), shown)
                })
                .unzip();
            return RowControl::Choice {
                items,
                values: Some(values),
            };
        }
        if row.id == ids::EDITOR_DICTIONARY_LANGUAGE {
            let (values, items) = spelling_choices(cx)
                .dictionaries
                .into_iter()
                .map(|(symbol, name)| (symbol, SharedString::from(name)))
                .unzip();
            return RowControl::Choice {
                items,
                values: Some(values),
            };
        }
        if row.id == ids::VIDEO_SUBTITLE_PROVIDER {
            let values = subtitle_renderers(cx);
            let items = values
                .iter()
                .map(|name| renderer_label(name, self.i18n.read(cx).runtime()).into())
                .collect();
            return RowControl::Choice {
                items,
                values: Some(values),
            };
        }
        if row.id == ids::APPEARANCE_ICON_THEME {
            let themes = IconBridge::try_global(cx)
                .map(|bridge| bridge.plugin_themes())
                .unwrap_or_default();
            let (values, items) = std::iter::once((
                "hikarisub".to_owned(),
                SharedString::new_static("HikariSub"),
            ))
            .chain(
                themes
                    .into_iter()
                    .map(|(id, title, plugin)| (id, format!("{title} — {plugin}").into())),
            )
            .unzip();
            return RowControl::Choice {
                items,
                values: Some(values),
            };
        }
        if row.id == ids::VIDEO_ZOOM_PERCENT {
            return RowControl::Percent;
        }
        if row.id == ids::AUDIO_OUTPUT_DEVICE {
            return RowControl::OutputDevice;
        }
        if let Some(choices) = &self.style_choices {
            let names = |names: &[String]| {
                (
                    names.to_vec(),
                    names.iter().map(|n| n.clone().into()).collect(),
                )
            };
            let offered: Option<(Vec<String>, Vec<SharedString>)> = match row.id.as_str() {
                ids::CONVERT_STYLE_CATALOG => Some(names(&choices.catalogues)),
                ids::CONVERT_STYLE => Some(names(&choices.styles)),
                ids::NEW_STYLE_CATALOG => {
                    let (mut values, mut items) = names(&choices.catalogues);
                    values.insert(0, String::new());
                    items.insert(0, self.tr("options-built-in-default", cx));
                    Some((values, items))
                }
                _ => None,
            };
            if let Some((values, items)) = offered {
                return RowControl::Choice {
                    items,
                    values: Some(values),
                };
            }
        }
        if row.id == ids::TRANSLATION_GLOSSARY {
            return RowControl::Value;
        }
        match (binding.map(|b| b.control), &row.value) {
            (Some(OptionsControl::Language), _) => {
                let runtime = self.i18n.read(cx);
                let mut items: Vec<SharedString> = vec!["English".into()];
                let mut values = vec!["en".to_owned()];
                for tag in runtime.runtime().available_languages() {
                    if tag == "en" || tag.starts_with("en-") || tag.starts_with("en_") {
                        continue;
                    }
                    items.push(
                        hikari_i18n::native_name(tag)
                            .map(SharedString::new_static)
                            .unwrap_or_else(|| tag.clone().into()),
                    );
                    values.push(tag.clone());
                }
                RowControl::Choice {
                    items,
                    values: Some(values),
                }
            }
            (Some(OptionsControl::IndexChoice), SettingValue::Int(_)) => {
                let entries = binding.map_or(0, |b| b.entries);
                RowControl::Choice {
                    items: (1..=entries).map(|n| n.to_string().into()).collect(),
                    values: None,
                }
            }
            (Some(OptionsControl::Number), SettingValue::Int(_)) => {
                let b = binding.expect("number binding");
                RowControl::Number(NumberSpec {
                    min: b.min,
                    max: b.max,
                    unit: None,
                })
            }
            (_, SettingValue::Bool(_)) => RowControl::Check,
            (_, SettingValue::Int(_)) => RowControl::Number(NumberSpec {
                min: i64::from(i32::MIN),
                max: i64::from(i32::MAX),
                unit: None,
            }),
            (_, SettingValue::Text(_)) => RowControl::Text,
            (_, SettingValue::List(_)) => RowControl::Value,
        }
    }

    /// The field at `key`, taking `stored` only when that changed since it was last shown: focus
    /// leaving a field redraws it before `InputEvent::Blur` saves what was typed.
    pub(crate) fn row_input(
        &mut self,
        key: &str,
        stored: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        let input = self.inputs.get_mut(key)?;
        let field = input.field.clone();
        if input.shown.as_deref() != Some(stored) {
            input.shown = Some(stored.to_owned());
            let typed = field.read(cx).value();
            let still_typing =
                typed.trim() == stored && field.read(cx).focus_handle(cx).is_focused(window);
            if typed.as_ref() != stored && !still_typing {
                let stored = stored.to_owned();
                field.update(cx, |field, cx| field.set_value(stored, window, cx));
            }
        }
        Some(field)
    }

    pub(crate) fn show_stored_values(&mut self) {
        for input in self.inputs.values_mut() {
            input.shown = None;
        }
    }

    pub(crate) fn row_input_with_placeholder(
        &mut self,
        key: &str,
        stored: &str,
        placeholder: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<InputState>> {
        let field = self.row_input(key, stored, window, cx)?;
        if field.read(cx).presentation().placeholder() != placeholder {
            let placeholder = placeholder.clone();
            field.update(cx, |field, cx| {
                field.set_placeholder(placeholder, window, cx);
            });
        }
        Some(field)
    }

    pub(crate) fn save_typed_fields(&mut self, cx: &mut Context<Self>) {
        let unsaved: Vec<_> = self.inputs.values().filter_map(|i| i.unsaved(cx)).collect();
        for (save, typed) in unsaved {
            save(self, &typed, cx);
        }
    }

    pub(crate) fn show_stored_value(&mut self, key: &str) {
        if let Some(input) = self.inputs.get_mut(key) {
            input.shown = None;
        }
    }

    pub(crate) fn input_for(
        &mut self,
        setting: &str,
        kind: InputKind,
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.row_input(setting, current, window, cx) {
            return existing;
        }
        let initial = current.to_owned();
        let state = cx.new(|cx| {
            let mut state = InputState::new(window, cx).default_value(initial);
            if matches!(kind, InputKind::Number(_)) {
                state.set_text_align(TextAlign::Center, cx);
            }
            if setting == ids::TRANSLATION_SOURCE_LANGUAGE {
                state = state.placeholder(self.tr("project-detect", cx));
            }
            state
        });
        let id = setting.to_owned();
        let save: SaveTyped = Rc::new(move |this, text, cx| this.commit_input(&id, kind, text, cx));
        let on_leave = Rc::clone(&save);
        let key = setting.to_owned();
        let is_text = kind == InputKind::Text;
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _window, cx| match event {
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    let text = state.read(cx).value();
                    on_leave(this, &text, cx);
                }
                InputEvent::Focus if is_text => this.remember_text(&key, cx),
                InputEvent::Change if is_text => this.save_text_soon(&key, cx),
                _ => {}
            },
        );
        self.input_subscriptions.push(sub);
        self.inputs
            .insert(setting.to_owned(), RowInput::new(&state, current, save));
        state
    }

    fn commit_input(&mut self, setting: &str, kind: InputKind, text: &str, cx: &mut Context<Self>) {
        self.show_stored_value(setting);
        let value = match kind {
            InputKind::Percent if text.is_empty() => {
                self.reset_setting(setting, cx);
                return;
            }
            InputKind::Percent => {
                let shown = number_of(&self.settings.read(cx).value(setting, WindowId::YOURS));
                match text.parse::<i64>() {
                    Ok(n) if n != start_zoom_shown(shown) => SettingValue::Int(n),
                    _ => {
                        cx.notify();
                        return;
                    }
                }
            }
            InputKind::Number(spec) => {
                let digits: String = text
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == '-')
                    .collect();
                let Ok(n) = digits.parse::<i64>() else {
                    cx.notify();
                    return;
                };
                let n = clamp_number_setting(setting, spec, n);
                let stored = self.settings.read(cx).value(setting, WindowId::YOURS);
                if n == number_shown(setting, &stored) {
                    cx.notify();
                    return;
                }
                number_setting_value(setting, n)
            }
            InputKind::Text => SettingValue::Text(text.to_owned()),
        };
        if self.settings.read(cx).value(setting, WindowId::YOURS) != value {
            let _ = self.set_setting(setting, value, cx);
        }
        cx.notify();
    }

    fn step_number(&mut self, setting: &str, spec: NumberSpec, delta: i64, cx: &mut Context<Self>) {
        let unsaved = self.inputs.get(setting).and_then(|i| i.unsaved(cx));
        if let Some((save, typed)) = unsaved {
            save(self, &typed, cx);
        }
        let value = self.settings.read(cx).value(setting, WindowId::YOURS);
        let current = number_shown(setting, &value);
        let next = step_number_setting(setting, spec, current, delta);
        if next != current {
            let _ = self.set_setting(setting, number_setting_value(setting, next), cx);
        }
    }

    pub(crate) fn render_qt_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let entries = self.sidebar_entries(cx);
        let mut list = div()
            .id("settings-pages")
            .flex()
            .flex_col()
            .size_full()
            .gap(px(TREE_ROW_SPACING))
            .py(px(TREE_PADDING))
            .role(accesskit::Role::Tree)
            .aria_label(self.tr("options-settings-contents", cx))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if !key.modifiers.modified() && this.press_tree_key(&key.key, cx) {
                    cx.stop_propagation();
                }
            }))
            .overflow_y_scroll()
            .track_scroll(&self.tree_scroll);
        self.keep_current_node_in_view(&entries);
        let focused = self.focus_handle.is_focused(window);
        let mut prev_was_section = false;
        for (idx, entry) in entries.into_iter().enumerate() {
            let selected = self.is_current_node(&entry.kind);
            let is_section = matches!(entry.kind, SidebarEntryKind::Section { .. });
            let is_active_parent = matches!(
                &entry.kind,
                SidebarEntryKind::Page { page_id, .. }
                    if self.active_section.is_some() && self.active_page == *page_id
            );
            let kind = entry.kind.clone();
            let text_hover = rgba(c.text);
            let bg_hover = rgba(c.hover);
            let pill = selected.then(|| {
                let bar = div()
                    .absolute()
                    .top(px(SIDEBAR_ACTIVE_PILL_INSET_Y_PX))
                    .bottom(px(SIDEBAR_ACTIVE_PILL_INSET_Y_PX))
                    .w(px(SIDEBAR_ACTIVE_PILL_WIDTH_PX))
                    .rounded(px(SIDEBAR_ACTIVE_PILL_WIDTH_PX / 2.0))
                    .bg(rgba(c.accent));
                if dir.is_rtl() {
                    bar.right(px(0.0))
                } else {
                    bar.left(px(0.0))
                }
            });
            let mut row = div()
                .id(("settings-node", idx))
                .relative()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .flex_shrink_0()
                .h(px(SIDEBAR_ROW_HEIGHT_PX))
                .mx(px(SIDEBAR_ROW_INSET_X_PX))
                .when(!is_section && prev_was_section, |el| {
                    el.mt(px(TREE_GROUP_GAP))
                })
                .pe_for(dir, px(SIDEBAR_ROW_PAD_X_PX))
                .gap(px(SIDEBAR_CHEVRON_GAP_PX))
                .rounded(px(SIDEBAR_ROW_RADIUS_PX))
                .text_color(rgba(if selected || !is_section {
                    c.text
                } else {
                    c.muted
                }))
                .when(selected, |el| {
                    el.bg(rgba(c.select)).font_weight(FontWeight::SEMIBOLD)
                })
                .when(!selected && is_active_parent, |el| {
                    el.font_weight(FontWeight::MEDIUM)
                })
                .when(!selected, |el| {
                    el.hover(move |s| {
                        let s = s.bg(bg_hover);
                        if is_section {
                            s.text_color(text_hover)
                        } else {
                            s
                        }
                    })
                })
                .cursor_pointer()
                .role(accesskit::Role::TreeItem)
                .aria_label(entry.label.clone())
                .aria_level(usize::from(entry.depth) + 1)
                .aria_selected(selected)
                .when(selected && focused, |el| el.aria_active_descendant())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| this.open_node(&kind, cx)))
                .children(pill);
            match &entry.kind {
                SidebarEntryKind::Page {
                    page_id,
                    icon,
                    has_children,
                    expanded,
                    ..
                } => {
                    row = row
                        .ps_for(dir, px(entry.left_padding_px()))
                        .when(*has_children, |el| el.aria_expanded(*expanded));
                    let fold_id = page_id.clone();
                    let chevron_ink = if selected { c.text } else { c.muted };
                    let mark = div()
                        .id(("settings-fold", idx))
                        .size(px(SIDEBAR_CHEVRON_WIDTH_PX))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(*has_children, |el| {
                            let arrow = if *expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            };
                            el.children(icon_element(
                                arrow,
                                SIDEBAR_CHEVRON_WIDTH_PX,
                                chevron_ink,
                                false,
                                window,
                                cx,
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_page_expanded(&fold_id, cx);
                                }),
                            )
                        });
                    let icon_ink = if selected {
                        c.accent
                    } else if is_active_parent {
                        c.text
                    } else {
                        c.muted
                    };
                    let page_icon = icon.as_deref().and_then(|role| {
                        icon_element(role, SIDEBAR_ICON_WIDTH_PX, icon_ink, false, window, cx)
                    });
                    row = row.child(mark).child(
                        div()
                            .size(px(SIDEBAR_ICON_WIDTH_PX))
                            .flex_shrink_0()
                            .children(page_icon),
                    );
                }
                SidebarEntryKind::Section { .. } => {
                    row = row.ps_for(dir, px(entry.left_padding_px()));
                }
            }
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(entry.label.clone()),
            );
            if let SidebarEntryKind::Page { page_id, .. } = &entry.kind
                && page_id != PLUGINS_PAGE
                && self.page_state.read(cx).tab == SettingsTab::Yours
            {
                let (page, title) = (page_id.clone(), entry.label.clone());
                row = row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.open_page_menu(
                            page.clone(),
                            title.clone(),
                            event.position,
                            window,
                            cx,
                        );
                    }),
                );
            }
            if let Some(count) = entry.match_count {
                let badge_bg = if selected { c.panel } else { c.raised };
                let badge_ink = if selected { c.text } else { c.muted };
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .h(px(18.0))
                        .min_w(px(20.0))
                        .px(px(6.0))
                        .rounded(px(9.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgba(badge_bg))
                        .when(c.high_contrast, |el| {
                            el.border_1().border_color(rgba(c.line))
                        })
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgba(badge_ink))
                        .child(count.to_string()),
                );
            }
            list = list.child(row);
            prev_was_section = is_section;
        }
        div()
            .flex_shrink_0()
            .w(px(SIDEBAR_WIDTH_PX))
            .h_full()
            .bg(rgba(active_theme(cx).roles.background()))
            .map(|el| match dir {
                LayoutDirection::Ltr => el.border_r_1(),
                LayoutDirection::Rtl => el.border_l_1(),
            })
            .border_color(rgba(c.line))
            .child(list)
            .into_any_element()
    }

    pub(crate) fn render_section(
        &mut self,
        index: usize,
        section: &str,
        rows: Vec<VisibleSettingRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let title = {
            let i18n = self.i18n.read(cx);
            catalogue_section_title(section, &|id| i18n.runtime().get(id))
        };
        let body = self
            .section_view(section, &rows, window, cx)
            .unwrap_or_else(|| {
                let items: Vec<_> = rows
                    .into_iter()
                    .map(|row| self.render_row(row, window, cx))
                    .collect();
                divided_card_rows(items, &c)
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .when(index > 0, |el| el.mt(px(SECTION_TOP)))
            .child(
                div()
                    .px(px(2.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_height(px(label_height(window, cx)))
                    .text_color(rgba(c.text))
                    .child(title),
            )
            .child(section_card(&c).child(body))
            .into_any_element()
    }

    pub(crate) fn render_row(
        &mut self,
        row: VisibleSettingRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = self.row_control(&row, cx);
        let mut frame = RowFrame::plain(row.id.clone(), row.label.clone().into());
        frame.settings = vec![row.id.clone()];
        if row.id == ids::AUDIO_OUTPUT_DEVICE {
            frame
                .settings
                .insert(0, ids::AUDIO_OUTPUT_DEVICE_NAME.to_owned());
        }
        frame.note = self.row_note(&row, cx);
        frame.under.extend(self.yours_elsewhere(&row.id, cx));
        if matches!(control, RowControl::Check) {
            let checked = matches!(row.value, SettingValue::Bool(true));
            let toggled = row.id.clone();
            let panel = cx.entity().downgrade();
            frame.inline = Some(
                CheckBox::new(format!("setting-{}", row.id), row.label.clone())
                    .checked(checked)
                    .inset(1.0, 9.0)
                    .on_toggle(move |on, _, cx| {
                        let _ = panel.update(cx, |this, cx| {
                            let _ = this.set_setting(&toggled, SettingValue::Bool(on), cx);
                        });
                    })
                    .into_any_element(),
            );
            return self.render_frame(frame, Vec::new(), window, cx);
        }
        let mut controls = vec![self.render_control(&row.id, &row.value, control, window, cx)];
        controls.extend(self.row_extras(&row.id, cx));
        self.render_frame(frame, controls, window, cx)
    }

    pub(crate) fn setting_name(&self, id: &str, cx: &App) -> SharedString {
        let i18n = self.i18n.read(cx);
        catalogue_label(id, &|ftl| catalogue_text(i18n.runtime(), ftl)).into()
    }

    pub(crate) fn render_control(
        &mut self,
        id: &str,
        value: &SettingValue,
        control: RowControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font_px = body_text_px(cx);
        let c = ControlColours::active(cx);
        let name = self.setting_name(id, cx);
        match control {
            RowControl::Number(spec) => {
                let current = number_shown(id, value).to_string();
                let input = self.input_for(id, InputKind::Number(spec), &current, window, cx);
                let step_id = id.to_owned();
                let this = cx.entity().downgrade();
                let stepper = spin_arrows(
                    &format!("spin-{id}"),
                    program_direction(cx),
                    &c,
                    move |delta, _window, cx| {
                        let _ =
                            this.update(cx, |this, cx| this.step_number(&step_id, spec, delta, cx));
                    },
                );
                let unit = spec.unit.map(|unit| label_text(&unit, cx, &self.i18n));
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(6.0))
                    .child(with_tooltip(
                        input_frame(&input, false, window, cx)
                            .id(SharedString::from(format!("number-{id}")))
                            .w(px(NUMBER_WIDTH))
                            .h(px(spin_box_height(window, cx)))
                            .pe_for(program_direction(cx), px(12.0))
                            .child(sized_input(&input, name, font_px, cx).text_center())
                            .child(stepper),
                        number_tip(id).map(|tip| self.tr(tip, cx)),
                    ))
                    .when_some(unit, |el, unit| {
                        el.child(div().text_color(rgba(c.muted)).child(unit))
                    })
                    .into_any_element()
            }
            RowControl::Percent => {
                let current = start_zoom_shown(number_of(value)).to_string();
                let input = self.input_for(id, InputKind::Percent, &current, window, cx);
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        input_frame(&input, false, window, cx)
                            .w(px(NUMBER_WIDTH))
                            .child(sized_input(&input, name, font_px, cx)),
                    )
                    .child(div().text_color(rgba(c.muted)).child("%"))
                    .into_any_element()
            }
            RowControl::OutputDevice => self.output_device_box(window, cx),
            RowControl::Text => {
                let current = match value {
                    SettingValue::Text(t) => t.clone(),
                    _ => String::new(),
                };
                let input = self.input_for(id, InputKind::Text, &current, window, cx);
                input_frame(&input, false, window, cx)
                    .w(px(if id == ids::GRID_TAGS_SWAP_CHARACTER {
                        NUMBER_WIDTH
                    } else {
                        TEXT_FIELD_WIDTH
                    }))
                    .child(sized_input(&input, name, font_px, cx))
                    .into_any_element()
            }
            RowControl::Choice { items, values } => {
                let current = match (value, &values) {
                    (SettingValue::Int(n), None) => usize::try_from(*n).ok(),
                    (SettingValue::Text(t), Some(values)) => {
                        values.iter().position(|v| v == t).or_else(|| {
                            let can_be_missing = matches!(
                                id,
                                ids::CONVERT_STYLE_CATALOG
                                    | ids::CONVERT_STYLE
                                    | ids::EDITOR_DICTIONARY_LANGUAGE
                            );
                            (!can_be_missing).then_some(0)
                        })
                    }
                    _ => None,
                };
                let renderer = match (current, &values) {
                    (Some(index), Some(names)) if id == ids::VIDEO_SUBTITLE_PROVIDER => {
                        names.get(index).cloned()
                    }
                    _ => None,
                };
                let no_dictionary = (id == ids::EDITOR_DICTIONARY_LANGUAGE && current.is_none())
                    .then(|| self.no_dictionary_text(items.is_empty(), cx));
                let offers_nothing = no_dictionary.is_some() && items.is_empty();
                let panel = cx.entity().downgrade();
                let pick_id = id.to_owned();
                div()
                    .w(px(TEXT_FIELD_WIDTH))
                    .child(
                        ComboBox::new(format!("setting-{id}"), items, current)
                            .aria_label(name)
                            .disabled(offers_nothing || !self.row_enabled(id, cx))
                            .when_some(no_dictionary, ComboBox::display_text)
                            .when_some(renderer, ComboBox::display_text)
                            .list_fits_text()
                            .on_select(move |index, _window, cx| {
                                let value = match &values {
                                    Some(values) => SettingValue::Text(values[index].clone()),
                                    None => SettingValue::Int(index as i64),
                                };
                                let _ = panel.update(cx, |this, cx| {
                                    let _ = this.set_setting(&pick_id, value, cx);
                                    this.picked(&pick_id, cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .into_any_element()
            }
            RowControl::Value | RowControl::Check => {
                let text = match value {
                    SettingValue::List(items) => items.join(", "),
                    SettingValue::Text(t) => t.clone(),
                    SettingValue::Int(n) => n.to_string(),
                    SettingValue::Bool(b) => b.to_string(),
                };
                field_frame(FieldLook::default(), &c)
                    .flex_1()
                    .min_w_0()
                    .px(px(FIELD_TEXT_INSET))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_align_by(&text)
                    .child(text)
                    .into_any_element()
            }
        }
    }

    pub(crate) fn render_qt_dialog_header(
        &mut self,
        search: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.fill_search_field(window, cx);
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let open_file = self.tr("options-open-settings-file", cx);
        let search_name = self.tr("options-search-settings", cx);
        let has_query = !self.search_query().is_empty();
        let search_icon = div()
            .absolute()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .map(|el| {
                if dir.is_rtl() {
                    el.right(px(8.0))
                } else {
                    el.left(px(8.0))
                }
            })
            .children(icon_element("search", 15.0, c.muted, false, window, cx));
        let clear_button = has_query.then(|| {
            let clear_label = self.tr("options-clear", cx);
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .end_for(dir, px(2.0))
                .flex()
                .items_center()
                .child(
                    ToolButton::new("settings-clear-search", "tab-close", clear_label)
                        .side(20.0)
                        .icon_size(12.0)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_search("", cx);
                        })),
                )
        });
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .h(px(46.0))
            .px(px(14.0))
            .bg(rgba(c.panel))
            .child(
                input_frame(search, false, window, cx)
                    .flex_1()
                    .rounded(px(6.0))
                    .ps_for(dir, px(26.0))
                    .when(has_query, |el| el.pe_for(dir, px(24.0)))
                    .child(search_icon)
                    .child(sized_input(search, search_name, body_text_px(cx), cx))
                    .children(clear_button),
            )
            .child(self.filter_button(cx))
            .child(
                Button::new("settings-open-file", open_file)
                    .icon("folder-open")
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings_file(None, cx))),
            )
            .into_any_element()
    }

    pub(crate) fn render_file_problem(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if self.page_state.read(cx).tab != SettingsTab::Yours {
            return None;
        }
        let line = self.settings.read(cx).file_problem_line()?;
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let i18n = self.i18n.read(cx);
        let mut args = FluentArgs::new();
        args.set("arg1", line as i64);
        let text = format!(
            "{} {}",
            i18n.format("options-settings-toml-has-an-error", &args),
            i18n.get("options-hikarisub-keeps-the-last-values")
        );
        Some(
            div()
                .id("settings-file-problem")
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(10.0))
                .py(px(10.0))
                .px(px(14.0))
                .rounded(px(SECTION_CARD_RADIUS))
                .bg(rgba(active_theme(cx).danger_fill()))
                .border_1()
                .border_color(rgba(c.danger))
                .when_some(
                    icon_element("notice-error", 16.0, c.danger, false, window, cx),
                    |el, icon| el.child(icon),
                )
                .child(div().flex_1().child(text))
                .into_any_element(),
        )
    }

    pub(crate) fn render_scope_tabs(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.page_state.read(cx);
        state.project_root.as_ref()?;
        let tab = state.tab;
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let yours = self.i18n.read(cx).get("project-yours").into_owned();
        let project = self.project_scope_label(cx)?;
        let tab_el = |id: &'static str,
                      label: String,
                      on: bool,
                      target: SettingsTab,
                      cx: &mut Context<Self>| {
            let text_col = rgba(c.text);
            let hover_bg = rgba(c.hover);
            div()
                .id(id)
                .role(accesskit::Role::Tab)
                .aria_label(label.clone())
                .aria_selected(on)
                .h(px(32.0))
                .px(px(12.0))
                .rounded_t(px(6.0))
                .flex()
                .items_center()
                .border_b_2()
                .border_color(if on {
                    rgba(c.accent)
                } else {
                    gpui::rgba(0x0000_0000)
                })
                .text_color(rgba(if on { c.text } else { c.muted }))
                .when(on, |el| el.font_weight(FontWeight::SEMIBOLD))
                .when(!on, |el| {
                    el.hover(move |s| s.text_color(text_col).bg(hover_bg))
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(target, cx)))
                .child(label)
        };
        Some(
            div()
                .id("settings-scope-tabs")
                .role(accesskit::Role::TabList)
                .flex()
                .flex_row_for(dir)
                .gap(px(4.0))
                .px(px(14.0))
                .pt(px(2.0))
                .bg(rgba(c.panel))
                .child(tab_el(
                    "settings-scope-yours",
                    yours,
                    tab == SettingsTab::Yours,
                    SettingsTab::Yours,
                    cx,
                ))
                .child(tab_el(
                    "settings-scope-project",
                    project,
                    tab == SettingsTab::Project,
                    SettingsTab::Project,
                    cx,
                ))
                .into_any_element(),
        )
    }
}

pub(crate) fn sized_input(
    state: &Entity<InputState>,
    name: impl Into<SharedString>,
    font_px: Pixels,
    cx: &App,
) -> Input {
    let c = ControlColours::active(cx);
    let input = state.read(cx);
    let shown = if input.value().is_empty() {
        input.presentation().placeholder().clone()
    } else {
        input.value()
    };
    Input::new(state)
        .text_align_by(&shown)
        .aria_label(name)
        .appearance(false)
        .selection_colors(rgba(c.accent), rgba(c.on_accent))
        .with_size(Size::Size(font_px / 0.875))
        .h(px(22.0))
        .px(px(FIELD_TEXT_INSET))
}

/// The line height qt-final's fonts give text of `size`.
pub(crate) fn line_of(size: f32, cx: &App) -> Pixels {
    let font = UiFont::current(cx);
    px((f32::from(font.line_height) * size / f32::from(font.size)).ceil())
}

/// The frame of a text field, with its look and its text menu.
pub(crate) fn input_frame(
    input: &Entity<InputState>,
    disabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let look = input_look(input, disabled, window, cx);
    let frame = field_frame(look, &ControlColours::active(cx));
    with_text_menu(frame, input, window, cx)
}

fn input_look(state: &Entity<InputState>, disabled: bool, window: &Window, cx: &App) -> FieldLook {
    let focus = state.read(cx).focus_handle(cx);
    let editing = !disabled && focus.is_focused(window);
    FieldLook {
        disabled,
        editing,
        keyboard_focus: editing && tab_focused(&focus, window, cx),
        ..FieldLook::default()
    }
}

fn spin_arrows(
    id: &str,
    dir: LayoutDirection,
    c: &ControlColours,
    on_step: impl Fn(i64, &mut Window, &mut App) + 'static,
) -> Div {
    let on_step = Rc::new(on_step);
    let (ink, hover, pressed) = (rgba(c.muted), rgba(c.hover), rgba(c.pressed));
    let arrow = |up: bool| {
        let on_step = Rc::clone(&on_step);
        div()
            .id(SharedString::from(format!(
                "{id}-{}",
                if up { "up" } else { "down" }
            )))
            .w(px(12.0))
            .h(px(10.0))
            .rounded(px(2.0))
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                on_step(if up { 1 } else { -1 }, window, cx);
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let at = Bounds::new(
                            point(bounds.origin.x + px(2.0), bounds.origin.y + px(3.0)),
                            size(px(8.0), px(4.0)),
                        );
                        paint_chevron(window, at, up, ink);
                    },
                )
                .size_full(),
            )
    };
    div()
        .absolute()
        .end_for(dir, px(3.0))
        .top(px(1.0))
        .flex()
        .flex_col()
        .child(arrow(true))
        .child(arrow(false))
}

pub(crate) fn body_text_px(cx: &App) -> Pixels {
    px(cx
        .try_global::<crate::sync::FontUpdateState>()
        .map_or(BODY_TEXT_FALLBACK_PX, |font| font.size_px))
}

/// The start zoom in percent: values outside the range zoom mode uses show as twice the size.
fn start_zoom_shown(stored: i64) -> i64 {
    if (100..=1100).contains(&stored) {
        stored
    } else {
        200
    }
}

fn number_tip(setting: &str) -> Option<&'static str> {
    (setting == ids::AUDIO_CACHE_FILES_LIMIT).then_some("options-0-10000-at-0-audio")
}

fn number_shown(setting: &str, stored: &SettingValue) -> i64 {
    match number_of(stored) {
        0 if setting == ids::PROGRAM_TAB_TEXT_MAX_CHARS => TAB_TEXT_SHOWN_WHEN_UNSET,
        n => n,
    }
}

fn clamp_number_setting(setting: &str, spec: NumberSpec, value: i64) -> i64 {
    let clamped = value.clamp(spec.min, spec.max);
    if setting == ids::TEXT_EDITOR_FONT_SIZE && clamped > 0 {
        clamped.max(6)
    } else {
        clamped
    }
}

fn step_number_setting(setting: &str, spec: NumberSpec, current: i64, delta: i64) -> i64 {
    let next = current.saturating_add(delta);
    if setting == ids::TEXT_EDITOR_FONT_SIZE {
        if current <= 0 {
            return if delta > 0 { 6 } else { 0 };
        }
        if delta < 0 && next < 6 {
            return 0;
        }
        return next.clamp(6, spec.max);
    }
    next.clamp(spec.min, spec.max)
}

fn number_of(value: &SettingValue) -> i64 {
    match value {
        SettingValue::Int(n) => *n,
        SettingValue::Text(text) => text.trim().parse().unwrap_or(0),
        SettingValue::Bool(on) => i64::from(*on),
        SettingValue::List(_) => 0,
    }
}

/// A number row's value in its setting's own type: text settings such as `convert.resolutionWidth` keep digits.
fn number_setting_value(setting: &str, n: i64) -> SettingValue {
    match find_setting(setting).map(|definition| definition.setting_type) {
        Some(SettingType::String) => SettingValue::Text(n.to_string()),
        _ => SettingValue::Int(n),
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn number_rows_keep_what_was_typed_or_stepped_when_focus_leaves_or_the_window_closes(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let shown = settings.clone();
        let (panel, cx) = cx.add_window_view(move |_, cx| SettingsPanelView::new(shown, i18n, cx));
        let field = |panel: &Entity<SettingsPanelView>, setting: &str, cx: &App| {
            panel.read(cx).inputs[setting].field.clone()
        };
        let (kept, every) = (ids::AUTOSAVE_MAX_FILES, ids::AUTOSAVE_INTERVAL_SECONDS);
        let stored =
            |setting: &str, cx: &App| number_of(&settings.read(cx).value(setting, WindowId::YOURS));

        let unset = ids::PROGRAM_TAB_TEXT_MAX_CHARS;
        cx.update(|window, cx| {
            window.activate_window();
            let unset = field(&panel, unset, cx);
            unset.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let kept = field(&panel, kept, cx);
            kept.update(cx, |input, cx| {
                input.focus(window, cx);
                input.set_value("9", window, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let every = field(&panel, every, cx);
            every.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(stored(unset, cx), 0));
        cx.update(|_, cx| {
            assert_eq!(stored(kept, cx), 9);
            assert_eq!(field(&panel, kept, cx).read(cx).value().as_ref(), "9");
        });

        let before = cx.update(|_, cx| stored(every, cx));
        let spec = NumberSpec {
            min: 5,
            max: 3600,
            unit: None,
        };
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| panel.step_number(every, spec, 1, cx));
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let kept = field(&panel, kept, cx);
            kept.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.run_until_parked();
        cx.update(|_, cx| assert_eq!(stored(every, cx), before + 1));

        let zoom = ids::VIDEO_ZOOM_PERCENT;
        for (typed, kept) in [("200", 0), ("150", 150), ("", 0)] {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.commit_input(zoom, InputKind::Percent, typed, cx);
                });
                assert_eq!(stored(zoom, cx), kept, "{typed:?}");
            });
        }

        cx.update(|window, cx| {
            let kept = field(&panel, kept, cx);
            kept.update(cx, |input, cx| input.set_value("12", window, cx));
            assert_eq!(stored(ids::AUTOSAVE_MAX_FILES, cx), 9);
            panel.update(cx, |panel, cx| panel.save_typed_fields(cx));
            assert_eq!(stored(ids::AUTOSAVE_MAX_FILES, cx), 12);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            let kept = field(&panel, kept, cx);
            kept.update(cx, |input, cx| input.set_value("50", window, cx));
            let spec = number_spec(ids::AUTOSAVE_MAX_FILES).expect("kept files spec");
            panel.update(cx, |panel, cx| {
                panel.step_number(ids::AUTOSAVE_MAX_FILES, spec, 1, cx);
            });
            assert_eq!(stored(ids::AUTOSAVE_MAX_FILES, cx), 51);
        });

        let font_spec = number_spec(ids::TEXT_EDITOR_FONT_SIZE).expect("editor font size spec");
        assert_eq!(
            step_number_setting(ids::TEXT_EDITOR_FONT_SIZE, font_spec, 0, 1),
            6
        );
        assert_eq!(
            step_number_setting(ids::TEXT_EDITOR_FONT_SIZE, font_spec, 6, -1),
            0
        );
        assert_eq!(
            clamp_number_setting(ids::TEXT_EDITOR_FONT_SIZE, font_spec, 3),
            6
        );
        assert_eq!(
            clamp_number_setting(ids::TEXT_EDITOR_FONT_SIZE, font_spec, 0),
            0
        );
        assert_eq!(
            clamp_number_setting(ids::TEXT_EDITOR_FONT_SIZE, font_spec, 99),
            72
        );
    }
}
