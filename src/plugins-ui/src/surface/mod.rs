mod canvas;
mod grid;
mod list;
pub(crate) mod values;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, ElementId, Entity, Focusable as _,
    FontWeight, IntoElement, KeyDownEvent, ObjectFit, Pixels, Render, SharedString, Stateful,
    Subscription, WeakEntity, Window, accesskit, canvas as measure, div, img, prelude::*, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use hikari_shell::controls::{
    BODY_TEXT, Button, CONTROL_HEIGHT, CheckBox, ComboBox, ControlColours, FieldAlign, FieldInput,
    FieldLook, HkTooltip as _, LinkButton, ProgressBar, RADIUS, Segment, SegmentedButtons, Slider,
    Tab, TabBar, TextField, ToolButton, control_focus, field_frame, focus_outline, rgba,
    tab_focused,
};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, EmptyStateView, I18nHandle,
    LayoutDirection, LocaleDirectionExt as _, SettingsHandle, active_settings_window,
    program_direction,
};
use hikari_theme::Colour;
use serde_json::{Map, Value, json};

use canvas::{Drawing, canvas_widget};
use list::{ListEvent, ListHandlers, ListLook, ListState, list_widget};
use values::{
    ass_colour, ass_text, clamped, flag, given_colour, items, json_number, number, number_text,
    text, time_text, typed_number, typed_time,
};

use crate::package_files::package_image;

const SPACING: f32 = 8.0;
const RADIO_SPACING: f32 = 12.0;
const HEADING_TEXT: f32 = 15.0;
const SMALL_TEXT: f32 = 12.0;
const NUMBER_WIDTH: f32 = 80.0;
const TIME_WIDTH: f32 = 100.0;
const SWATCH_WIDTH: f32 = 40.0;
const DEFAULT_AREA_ROWS: usize = 3;
const MAX_AREA_ROWS: usize = 200;

pub(crate) type SendEvent = Rc<dyn Fn(Map<String, Value>, &mut App)>;

#[derive(Clone)]
enum Field {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

struct FieldState {
    field: Field,
    tree: u64,
    shown: String,
    _events: Subscription,
}

struct ColourEdit {
    widget: String,
    before: String,
    alpha: bool,
}

/// Draws a plugin's widget tree with HikariSub's own controls, and sends what the user does.
pub(crate) struct PluginSurface {
    tree: Option<Arc<Value>>,
    generation: u64,
    package_root: PathBuf,
    send: SendEvent,
    fields: HashMap<String, FieldState>,
    lists: HashMap<String, ListState>,
    drawings: HashMap<String, Rc<Drawing>>,
    /// What the user set since the plugin last rendered.
    held: HashMap<String, Value>,
    pressed: Option<String>,
    colours: Option<(Entity<ColourPopover>, Subscription)>,
    colour_edit: Option<ColourEdit>,
}

fn each_widget<'a>(node: &'a Value, f: &mut impl FnMut(&'a Value)) {
    f(node);
    for child in items(node, "children") {
        each_widget(child, f);
    }
    for tab in items(node, "tabs") {
        if let Some(body) = tab.get("body") {
            each_widget(body, f);
        }
    }
}

fn fills_height(node: &Value) -> bool {
    let list = matches!(text(node, "kind"), "list" | "tree");
    flag(node, "grow") || (list && number(node, "height").unwrap_or_default() <= 0.0)
}

fn fills_width(node: &Value) -> bool {
    flag(node, "grow")
        || match text(node, "kind") {
            "text" | "text_area" | "dropdown" | "list" | "tree" | "tabs" | "progress"
            | "slider" | "group" | "row" | "column" | "grid" | "empty" => true,
            "canvas" => number(node, "width").is_none(),
            "label" => flag(node, "wrap"),
            _ => false,
        }
}

fn accessible_name(node: &Value) -> SharedString {
    let name = ["name", "label", "text", "title"]
        .into_iter()
        .map(|key| text(node, key))
        .find(|name| !name.is_empty());
    name.unwrap_or_default().to_owned().into()
}

fn shared(node: &Value, key: &str) -> SharedString {
    text(node, key).to_owned().into()
}

fn widget_id(node: &Value) -> SharedString {
    format!("pluginWidget_{}", text(node, "id")).into()
}

fn options(node: &Value) -> Vec<(String, SharedString)> {
    items(node, "options")
        .iter()
        .map(|option| match option.as_str() {
            Some(value) => (value.to_owned(), value.to_owned().into()),
            None => (text(option, "value").to_owned(), shared(option, "text")),
        })
        .collect()
}

fn number_filter(typed: &str) -> FieldInput {
    let plain = typed
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b','));
    if !plain {
        FieldInput::Invalid
    } else if typed.replace(',', ".").parse::<f64>().is_ok() {
        FieldInput::Acceptable
    } else {
        FieldInput::Intermediate
    }
}

/// The text a field shows for the plugin's value.
fn given_text(node: &Value) -> String {
    let value = number(node, "value").unwrap_or_default();
    match text(node, "kind") {
        "number" => number_text(value, node),
        "time" => time_text(value),
        _ => text(node, "value").to_owned(),
    }
}

impl PluginSurface {
    pub(crate) fn new(package_root: PathBuf, send: SendEvent) -> Self {
        Self {
            tree: None,
            generation: 0,
            package_root,
            send,
            fields: HashMap::new(),
            lists: HashMap::new(),
            drawings: HashMap::new(),
            held: HashMap::new(),
            pressed: None,
            colours: None,
            colour_edit: None,
        }
    }

    pub(crate) fn set_package_root(&mut self, root: PathBuf) {
        self.package_root = root;
    }

    pub(crate) fn set_tree(&mut self, tree: Option<Arc<Value>>, cx: &mut Context<Self>) {
        let same = match (&self.tree, &tree) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.generation += 1;
        self.drawings.clear();
        let mut widgets = HashMap::new();
        if let Some(tree) = &tree {
            each_widget(tree, &mut |node| {
                let id = text(node, "id");
                if !id.is_empty() {
                    widgets.insert(id.to_owned(), node);
                }
            });
        }
        let picked = self.colour_edit.as_mut().and_then(|edit| {
            let node = *widgets.get(&edit.widget)?;
            if text(node, "kind") != "colour" {
                return None;
            }
            let before = std::mem::replace(&mut edit.before, given_colour(node));
            let held = self.held.get(&edit.widget).and_then(Value::as_str)?;
            (held != before).then(|| edit.widget.clone())
        });
        let pressed = self.pressed.as_ref();
        self.held
            .retain(|id, _| Some(id) == pressed || Some(id) == picked.as_ref());
        self.fields.retain(|id, _| widgets.contains_key(id));
        self.lists.retain(|id, _| widgets.contains_key(id));
        for (id, node) in widgets {
            if let Some(list) = self.lists.get_mut(&id) {
                list.tree_changed(node);
            }
            if text(node, "kind") == "canvas" {
                let drawing = Drawing::read(node, &self.package_root);
                self.drawings.insert(id, Rc::new(drawing));
            }
        }
        self.tree = tree;
        cx.notify();
    }

    fn emit(&self, widget: &str, event: Value, cx: &mut App) {
        let Value::Object(mut event) = event else {
            return;
        };
        event.insert("widget".to_owned(), json!(widget));
        (self.send)(event, cx);
    }

    fn change(&mut self, widget: &str, value: Value, cx: &mut Context<Self>) {
        self.held.insert(widget.to_owned(), value.clone());
        self.emit(widget, json!({"kind": "change", "value": value}), cx);
        cx.notify();
    }

    fn value(&self, node: &Value) -> Option<Value> {
        let held = self.held.get(text(node, "id"));
        held.or_else(|| node.get("value")).cloned()
    }

    fn click(node: &Value, cx: &Context<Self>) -> impl Fn(&mut App) + use<> {
        let (this, id) = (cx.weak_entity(), text(node, "id").to_owned());
        move |cx| {
            let _ = this.update(cx, |this, cx| this.emit(&id, json!({"kind": "click"}), cx));
        }
    }

    fn changer(node: &Value, cx: &Context<Self>) -> impl Fn(Value, &mut App) + use<> {
        let (this, id) = (cx.weak_entity(), text(node, "id").to_owned());
        move |value, cx| {
            let _ = this.update(cx, |this, cx| this.change(&id, value, cx));
        }
    }

    fn field(&mut self, node: &Value, window: &mut Window, cx: &mut Context<Self>) -> Field {
        let id = text(node, "id").to_owned();
        let given = given_text(node);
        let generation = self.generation;
        if let Some(state) = self.fields.get_mut(&id) {
            let field = state.field.clone();
            if state.tree != generation {
                state.tree = generation;
                let focus = match &field {
                    Field::Line(input) => input.read(cx).focus_handle(cx),
                    Field::Area(input) => input.read(cx).focus_handle(cx),
                };
                if !focus.is_focused(window) {
                    state.shown.clone_from(&given);
                    set_field_text(&field, given, window, cx);
                }
            }
            return field;
        }
        let placeholder = shared(node, "placeholder");
        let (field, events) = if text(node, "kind") == "text_area" {
            let rows = number(node, "rows").map_or(0, |rows| rows as usize);
            let rows = if rows == 0 { DEFAULT_AREA_ROWS } else { rows };
            let shown = given.clone();
            let state = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(rows.min(MAX_AREA_ROWS), MAX_AREA_ROWS)
                    .placeholder(placeholder)
                    .default_value(shown)
            });
            let widget = id.clone();
            let events = cx.subscribe_in(
                &state,
                window,
                move |this, state, event: &InputEvent, window, cx| {
                    let focused = state.read(cx).focus_handle(cx).is_focused(window);
                    let typed = state.read(cx).value().to_string();
                    this.typed(&widget, event, typed, focused, window, cx);
                },
            );
            (Field::Area(state), events)
        } else {
            let shown = given.clone();
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(shown)
            });
            let widget = id.clone();
            let events = cx.subscribe_in(
                &state,
                window,
                move |this, state, event: &InputEvent, window, cx| {
                    let focused = state.read(cx).focus_handle(cx).is_focused(window);
                    let typed = state.read(cx).value().to_string();
                    this.typed(&widget, event, typed, focused, window, cx);
                },
            );
            (Field::Line(state), events)
        };
        let state = FieldState {
            field: field.clone(),
            tree: generation,
            shown: given,
            _events: events,
        };
        self.fields.insert(id, state);
        field
    }

    fn typed(
        &mut self,
        widget: &str,
        event: &InputEvent,
        typed: String,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self.node(widget) else {
            return;
        };
        let kind = text(&node, "kind").to_owned();
        if matches!(kind.as_str(), "number" | "time") {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                self.commit(&node, &typed, window, cx);
            }
            return;
        }
        match event {
            InputEvent::Change => {
                let Some(field) = self.fields.get_mut(widget) else {
                    return;
                };
                if focused && field.shown != typed {
                    field.shown.clone_from(&typed);
                    self.change(widget, json!(typed), cx);
                }
            }
            InputEvent::PressEnter { .. } if kind == "text" => {
                self.emit(widget, json!({"kind": "submit", "value": typed}), cx);
            }
            _ => {}
        }
    }

    fn node(&self, widget: &str) -> Option<Value> {
        let mut found = None;
        each_widget(self.tree.as_deref()?, &mut |node| {
            if text(node, "id") == widget {
                found = Some(node.clone());
            }
        });
        found
    }

    fn number_value(&self, node: &Value) -> f64 {
        self.value(node)
            .and_then(|v| v.as_f64())
            .unwrap_or_default()
    }

    fn commit(&mut self, node: &Value, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.number_value(node);
        let shown = self.fields.get(text(node, "id")).map(|field| &field.shown);
        if shown.is_some_and(|shown| shown == typed) {
            self.show_number(node, before, window, cx);
            return;
        }
        let is_time = text(node, "kind") == "time";
        let value = if is_time {
            typed_time(typed)
        } else {
            typed_number(typed, node)
        }
        .unwrap_or(before);
        self.show_number(node, value, window, cx);
        if value != before {
            self.change(text(node, "id"), json_number(value), cx);
        }
    }

    fn show_number(
        &mut self,
        node: &Value,
        value: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = if text(node, "kind") == "time" {
            time_text(value)
        } else {
            number_text(value, node)
        };
        if let Some(state) = self.fields.get_mut(text(node, "id")) {
            state.shown.clone_from(&shown);
            let field = state.field.clone();
            set_field_text(&field, shown, window, cx);
        }
    }

    fn step_number(
        &mut self,
        node: &Value,
        steps: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(FieldState {
            field: Field::Line(input),
            ..
        }) = self.fields.get(text(node, "id"))
        else {
            return;
        };
        let typed = input.read(cx).value().to_string();
        let from = typed_number(&typed, node).unwrap_or_else(|| self.number_value(node));
        let step = number(node, "step").filter(|s| *s != 0.0).unwrap_or(1.0);
        let value = clamped(from + steps * step, node);
        self.show_number(node, value, window, cx);
        self.change(text(node, "id"), json_number(value), cx);
    }

    fn colour_picker(&mut self, cx: &mut Context<Self>) -> Option<Entity<ColourPopover>> {
        if let Some((picker, _)) = &self.colours {
            return Some(picker.clone());
        }
        let i18n = cx.try_global::<I18nHandle>()?.0.clone();
        let settings = cx.try_global::<SettingsHandle>()?.0.clone();
        let window_id = active_settings_window(cx);
        let picker = cx.new(|cx| ColourPopover::installed(i18n, settings, window_id, cx));
        let events = cx.subscribe(&picker, |this, _, event, cx| this.colour_picked(event, cx));
        self.colours = Some((picker.clone(), events));
        Some(picker)
    }

    fn open_colour(
        &mut self,
        widget: &str,
        anchor: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let (Some(node), Some(picker)) = (self.node(widget), self.colour_picker(cx)) else {
            return;
        };
        if picker.read(cx).is_open() {
            let last = picker.update(cx, |picker, cx| picker.accept_for_reopen(cx));
            if let Some(colour) = last {
                self.colour_picked(&ColourPopoverEvent::Preview(colour), cx);
            }
            self.keep_colour(cx);
        }
        let before = self.colour_text(&node);
        let alpha = flag(&node, "alpha");
        let options = ColourPickerOptions {
            title: accessible_name(&node),
            has_alpha: alpha,
            anchor,
            ..ColourPickerOptions::default()
        };
        let colour = ass_colour(&before);
        self.colour_edit = Some(ColourEdit {
            widget: widget.to_owned(),
            before,
            alpha,
        });
        picker.update(cx, |picker, cx| picker.open_with(colour, options, cx));
        cx.notify();
    }

    fn colour_text(&self, node: &Value) -> String {
        let held = self.held.get(text(node, "id")).and_then(Value::as_str);
        held.map_or_else(|| given_colour(node), str::to_owned)
    }

    fn colour_picked(&mut self, event: &ColourPopoverEvent, cx: &mut Context<Self>) {
        match event {
            ColourPopoverEvent::Preview(colour) => {
                if let Some(edit) = &self.colour_edit {
                    let value = json!(ass_text(*colour, edit.alpha));
                    self.held.insert(edit.widget.clone(), value);
                }
            }
            ColourPopoverEvent::Accept(_) => self.keep_colour(cx),
            ColourPopoverEvent::Cancel => {
                if let Some(edit) = self.colour_edit.take() {
                    self.held.insert(edit.widget, json!(edit.before));
                }
            }
            ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => {}
        }
        cx.notify();
    }

    fn keep_colour(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.colour_edit.take() else {
            return;
        };
        if let Some(value) = self.held.get(&edit.widget).cloned()
            && value != json!(edit.before)
        {
            self.change(&edit.widget, value, cx);
        }
    }

    fn children(
        &mut self,
        nodes: &[Value],
        in_row: bool,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let dir = program_direction(cx);
        nodes
            .iter()
            .map(|node| {
                let child = self.widget(node, enabled, window, cx);
                let slot = div().flex().flex_col().min_w_0();
                let slot = if in_row {
                    match text(node, "kind") {
                        _ if flag(node, "grow") => slot.flex_1(),
                        "text" => slot.flex_1(),
                        "number" | "time" | "dropdown" | "choice" => slot.flex_initial(),
                        _ => slot.flex_none().max_w_full(),
                    }
                } else {
                    let slot = if fills_width(node) {
                        slot.w_full()
                    } else {
                        match dir {
                            LayoutDirection::Ltr => slot.items_start(),
                            LayoutDirection::Rtl => slot.items_end(),
                        }
                        .max_w_full()
                    };
                    if fills_height(node) {
                        slot.flex_grow(1.0).flex_shrink_0()
                    } else {
                        slot.flex_none()
                    }
                };
                slot.child(child).into_any_element()
            })
            .collect()
    }

    fn labelled(node: &Value, control: impl IntoElement, fills: bool, cx: &App) -> Div {
        let label = shared(node, "label");
        let slot = div().min_w_0().when(fills, Styled::flex_1);
        div()
            .w_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(SPACING))
            .when(!label.is_empty(), |row| {
                row.child(div().flex_none().child(label))
            })
            .child(slot.child(control))
    }

    fn widget(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = enabled && !flag(node, "disabled");
        let element = self.widget_body(node, enabled, window, cx);
        let tip = shared(node, "tooltip");
        if tip.is_empty() || text(node, "kind") == "icon_button" {
            return element;
        }
        let place = std::ptr::from_ref(node) as usize;
        div()
            .id(("plugin-tip", place))
            .min_w_0()
            .hk_tooltip(tip)
            .child(element)
            .into_any_element()
    }

    fn widget_body(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let id = widget_id(node);
        let name = accessible_name(node);
        match text(node, "kind") {
            "label" => label(node, &c).into_any_element(),
            "button" => {
                let click = Self::click(node, cx);
                let button = Button::new(id, shared(node, "text"))
                    .aria_label(name)
                    .disabled(!enabled)
                    .on_click(move |_, _, cx| click(cx));
                match text(node, "style") {
                    "primary" => button.primary(),
                    "danger" => button.danger(),
                    _ if text(node, "icon").is_empty() => button,
                    _ => button.icon(shared(node, "icon")),
                }
                .into_any_element()
            }
            "icon_button" => {
                let click = Self::click(node, cx);
                ToolButton::new(id, shared(node, "icon"), shared(node, "name"))
                    .checked(flag(node, "checked"))
                    .disabled(!enabled)
                    .on_click(move |_, _, cx| click(cx))
                    .into_any_element()
            }
            "text" => {
                let Field::Line(state) = self.field(node, window, cx) else {
                    return div().into_any_element();
                };
                let field = TextField::new(id, &state)
                    .aria_label(name)
                    .disabled(!enabled);
                Self::labelled(node, field, true, cx).into_any_element()
            }
            "text_area" => self.text_area(node, enabled, window, cx),
            "number" | "time" => self.number_field(node, enabled, window, cx),
            "check" => {
                let change = Self::changer(node, cx);
                CheckBox::new(id, shared(node, "text"))
                    .checked(self.value(node) == Some(Value::Bool(true)))
                    .disabled(!enabled)
                    .on_toggle(move |on, _, cx| change(Value::Bool(on), cx))
                    .into_any_element()
            }
            "choice" | "radio" | "dropdown" => self.choice(node, enabled, cx),
            "colour" => self.colour(node, enabled, window, cx),
            "slider" => self.slider(node, enabled, cx),
            "progress" => {
                let caption = shared(node, "text");
                let value = number(node, "value").map(|v| v as f32);
                let bar = ProgressBar::new(
                    ("plugin-progress", std::ptr::from_ref(node) as usize),
                    value,
                );
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .when(!caption.is_empty(), |column| {
                        column.child(div().w_full().truncate().child(caption))
                    })
                    .child(bar)
                    .into_any_element()
            }
            "list" | "tree" => self.list(node, enabled, cx),
            "tabs" => self.tabs(node, enabled, window, cx),
            "group" => {
                let children = self.children(items(node, "children"), false, enabled, window, cx);
                div()
                    .id(("plugin-group", std::ptr::from_ref(node) as usize))
                    .role(accesskit::Role::Group)
                    .aria_label(shared(node, "title"))
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_grow(1.0)
                    .gap(px(SPACING))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(shared(node, "title")),
                    )
                    .children(children)
                    .into_any_element()
            }
            "link" => {
                let click = Self::click(node, cx);
                let link = LinkButton::new(id, shared(node, "text"));
                let link = if enabled {
                    link.on_click(move |_, _, cx| click(cx))
                } else {
                    link
                };
                div().underline().child(link).into_any_element()
            }
            "image" => self.image(node).into_any_element(),
            "row" => {
                let children = self.children(items(node, "children"), true, enabled, window, cx);
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(SPACING))
                    .children(children)
                    .into_any_element()
            }
            "column" => {
                let children = self.children(items(node, "children"), false, enabled, window, cx);
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_grow(1.0)
                    .gap(px(SPACING))
                    .children(children)
                    .into_any_element()
            }
            "grid" => self.grid(node, enabled, window, cx),
            "empty" => div()
                .w_full()
                .flex_grow(1.0)
                .flex_shrink_0()
                .child(EmptyStateView::new(shared(node, "text")))
                .into_any_element(),
            "canvas" => {
                let widget = text(node, "id").to_owned();
                let drawing = self.drawings.get(&widget).cloned().unwrap_or_default();
                let this = cx.weak_entity();
                let on_pointer = Rc::new(move |event, cx: &mut App| {
                    let _ = this.update(cx, |this, cx| {
                        this.emit(&widget, Value::Object(event), cx);
                    });
                });
                canvas_widget(id, node, drawing, enabled, on_pointer, window, cx).into_any_element()
            }
            _ => div().into_any_element(),
        }
    }

    fn text_area(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Field::Area(state) = self.field(node, window, cx) else {
            return div().into_any_element();
        };
        let look = FieldLook {
            disabled: !enabled,
            editing: enabled && state.read(cx).focus_handle(cx).is_focused(window),
            ..FieldLook::default()
        };
        let area = field_frame(look, &ControlColours::active(cx))
            .id(widget_id(node))
            .w_full()
            .h_auto()
            .min_h(px(CONTROL_HEIGHT))
            .map(|area| match program_direction(cx) {
                LayoutDirection::Ltr => area.pl(px(4.0)),
                LayoutDirection::Rtl => area.pr(px(4.0)),
            })
            .py(px(5.0))
            .child(
                Textarea::new(&state)
                    .appearance(false)
                    .xsmall()
                    .disabled(!enabled)
                    .w_full()
                    .text_size(px(BODY_TEXT))
                    .aria_label(accessible_name(node)),
            );
        Self::labelled(node, area, true, cx).into_any_element()
    }

    fn number_field(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Field::Line(state) = self.field(node, window, cx) else {
            return div().into_any_element();
        };
        let is_time = text(node, "kind") == "time";
        let field = TextField::new(widget_id(node), &state)
            .aria_label(accessible_name(node))
            .align(FieldAlign::Right)
            .disabled(!enabled);
        let (field, width) = if is_time {
            (
                field.font(hikari_theme::DEFAULT_MONO_FONT_FAMILY, BODY_TEXT),
                TIME_WIDTH,
            )
        } else {
            (field.filter(number_filter), NUMBER_WIDTH)
        };
        let widget = text(node, "id").to_owned();
        let stepper = cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            let steps = match event.keystroke.key.as_str() {
                "up" => 1.0,
                "down" => -1.0,
                _ => return,
            };
            if let Some(node) = this.node(&widget) {
                this.step_number(&node, steps, window, cx);
                cx.stop_propagation();
            }
        });
        let unit = shared(node, "unit");
        let muted = rgba(ControlColours::active(cx).muted);
        let control = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .w(px(width))
                    .when(enabled && !is_time, |slot| slot.capture_key_down(stepper))
                    .child(field),
            )
            .when(!unit.is_empty(), |row| {
                row.child(div().text_color(muted).child(unit))
            });
        Self::labelled(node, control, false, cx).into_any_element()
    }

    fn choice(&mut self, node: &Value, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let options = options(node);
        let value = self.value(node);
        let value = value.as_ref().and_then(Value::as_str).unwrap_or_default();
        let current = options.iter().position(|(v, _)| v == value);
        let id = widget_id(node);
        let change = Rc::new(Self::changer(node, cx));
        let texts = options.iter().map(|(_, text)| text.clone());
        match text(node, "kind") {
            "choice" => {
                let segments = texts.map(Segment::new).collect();
                let buttons = SegmentedButtons::new(id, segments, current.unwrap_or(usize::MAX))
                    .disabled(!enabled)
                    .on_activate(move |index, _, cx| change(json!(options[index].0), cx));
                Self::labelled(node, buttons, false, cx).into_any_element()
            }
            "dropdown" => {
                let combo = ComboBox::new(id, texts.collect(), current)
                    .aria_label(accessible_name(node))
                    .disabled(!enabled)
                    .in_own_window()
                    .on_select(move |index, _, cx| change(json!(options[index].0), cx));
                Self::labelled(node, combo, true, cx).into_any_element()
            }
            _ => {
                let buttons = options.iter().enumerate().map(|(index, (value, text))| {
                    let (change, value) = (Rc::clone(&change), json!(value));
                    let button_id = SharedString::from(format!("{id}_{}", options[index].0));
                    CheckBox::radio(button_id, text.clone())
                        .checked(current == Some(index))
                        .disabled(!enabled)
                        .on_toggle(move |_, _, cx| change(value.clone(), cx))
                });
                let flow = div()
                    .id(id.clone())
                    .role(accesskit::Role::RadioGroup)
                    .aria_label(accessible_name(node))
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .flex_wrap()
                    .gap(px(RADIO_SPACING))
                    .children(buttons);
                Self::labelled(node, flow, true, cx).into_any_element()
            }
        }
    }

    fn colour(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let shown = self.colour_text(node);
        let picked = ass_colour(&shown);
        let id = widget_id(node);
        let bounds = window.use_keyed_state(
            ElementId::from((ElementId::from(id.clone()), "bounds")),
            cx,
            |_, _| None::<Bounds<Pixels>>,
        );
        let recorder = bounds.clone();
        let focus = control_focus(&ElementId::from(id.clone()), None, true, window, cx);
        let outlined = enabled && tab_focused(&focus, window, cx);
        let mut swatch = div()
            .id(id)
            .role(accesskit::Role::Button)
            .aria_label(accessible_name(node))
            .relative()
            .flex_none()
            .w(px(SWATCH_WIDTH))
            .h(px(CONTROL_HEIGHT))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(rgba(c.control))
            .bg(rgba(c.raised))
            .p(px(3.0))
            .child(
                measure(
                    move |at, _, cx| recorder.update(cx, |bounds, _| *bounds = Some(at)),
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .size_full()
                    .border_1()
                    .border_color(rgba(c.line))
                    .bg(rgba(Colour::from_rgb(picked.r, picked.g, picked.b))),
            );
        if enabled {
            let widget = text(node, "id").to_owned();
            swatch = swatch
                .track_focus(&focus)
                .when(outlined, |s| s.child(focus_outline(RADIUS, 1.0, &c)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let anchor = *bounds.read(cx);
                    this.open_colour(&widget, anchor, cx);
                }));
        }
        let control = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .child(swatch)
            .child(
                div()
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .child(shown),
            );
        Self::labelled(node, control, false, cx).into_any_element()
    }

    fn slider(&mut self, node: &Value, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let low = number(node, "minimum").unwrap_or_default();
        let high = number(node, "maximum").unwrap_or(1.0);
        let value = self.value(node).and_then(|v| v.as_f64()).unwrap_or(low);
        let change = Self::changer(node, cx);
        let slider = Slider::new(widget_id(node), value, low, high)
            .step(number(node, "step").unwrap_or_default())
            .aria_label(accessible_name(node))
            .disabled(!enabled)
            .on_change(move |value, _, cx| change(json_number(value), cx));
        let widget = text(node, "id").to_owned();
        let held = div()
            .id(SharedString::from(format!("pluginSlider_{widget}")))
            .w_full()
            .capture_any_mouse_down(cx.listener(move |this, _, _, _| {
                this.pressed = Some(widget.clone());
            }))
            .child(slider);
        Self::labelled(node, held, true, cx).into_any_element()
    }

    fn list(&mut self, node: &Value, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let widget = text(node, "id").to_owned();
        let this = cx.weak_entity();
        let sender = {
            let (this, widget) = (this.clone(), widget.clone());
            move |event, row: &SharedString, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.list_event(&widget, event, row, cx));
            }
        };
        let toggle = {
            let (this, widget) = (this.clone(), widget.clone());
            move |row: &SharedString, open, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(list) = this.lists.get_mut(&widget) {
                        list.toggle(row, open);
                        cx.notify();
                    }
                });
            }
        };
        let key = {
            let widget = widget.clone();
            move |event: &KeyDownEvent, _: &mut Window, cx: &mut App| {
                let key = event.keystroke.key.as_str();
                let walks = matches!(key, "up" | "down" | "left" | "right" | "enter");
                if !walks || event.keystroke.modifiers.modified() {
                    return;
                }
                let _ = this.update(cx, |this, cx| this.list_key(&widget, key, cx));
                cx.stop_propagation();
            }
        };
        let handlers = ListHandlers {
            send: Rc::new(sender),
            toggle: Rc::new(toggle),
            key: Rc::new(key),
        };
        let look = ListLook {
            id: widget_id(node),
            label: accessible_name(node),
            fixed_height: number(node, "height").unwrap_or_default() as f32,
            fills: fills_height(node),
            enabled,
        };
        let state = self
            .lists
            .entry(widget)
            .or_insert_with(|| ListState::new(cx));
        list_widget(look, node, state, handlers, cx)
    }

    fn list_key(&mut self, widget: &str, key: &str, cx: &mut Context<Self>) {
        let Some(node) = self.node(widget) else {
            return;
        };
        let Some(list) = self.lists.get_mut(widget) else {
            return;
        };
        if let Some((event, row)) = list.key(key, &node) {
            self.list_event(widget, event, &row, cx);
        }
        cx.notify();
    }

    fn list_event(
        &mut self,
        widget: &str,
        event: ListEvent,
        row: &SharedString,
        cx: &mut Context<Self>,
    ) {
        if let Some(list) = self.lists.get_mut(widget) {
            list.choose(row);
        }
        let kind = match event {
            ListEvent::Select => "select",
            ListEvent::Activate => "activate",
        };
        self.emit(widget, json!({"kind": kind, "value": row.as_ref()}), cx);
    }

    fn tabs(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = items(node, "tabs");
        let held = self.held.get(text(node, "id")).and_then(Value::as_u64);
        let given = || node.get("selected").and_then(Value::as_u64);
        let current = held.or_else(given).unwrap_or_default() as usize;
        let titles = tabs.iter().map(|tab| Tab::new(shared(tab, "text")));
        let mut bar = TabBar::new(widget_id(node), titles.collect(), current)
            .aria_label(accessible_name(node));
        if enabled {
            let change = Self::changer(node, cx);
            bar = bar.on_select(move |index, _, cx| change(json!(index), cx));
        }
        let body = tabs
            .get(current)
            .and_then(|tab| tab.get("body"))
            .map(|body| self.widget(body, enabled, window, cx));
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .gap(px(4.0))
            .child(bar)
            .children(body)
            .into_any_element()
    }

    fn grid(
        &mut self,
        node: &Value,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = number(node, "columns").map_or(1, |n| (n as usize).max(1));
        let cells: Vec<grid::Cell> = items(node, "children")
            .iter()
            .map(|child| grid::Cell {
                element: self.widget(child, enabled, window, cx),
                fills: fills_width(child),
            })
            .collect();
        let place = std::ptr::from_ref(node) as usize;
        grid::grid(
            ("plugin-grid", place).into(),
            columns,
            SPACING,
            cells,
            window,
            cx,
        )
        .into_any_element()
    }

    fn image(&self, node: &Value) -> Stateful<Div> {
        let name = shared(node, "name");
        let mut frame = div()
            .id(("plugin-image", std::ptr::from_ref(node) as usize))
            .flex_none()
            .max_w_full();
        if !name.is_empty() {
            frame = frame.role(accesskit::Role::Image).aria_label(name);
        }
        let Some(source) = package_image(&self.package_root, text(node, "src")) else {
            return frame;
        };
        let mut image = img(source).object_fit(ObjectFit::Contain).max_w_full();
        if let Some(width) = number(node, "width").filter(|w| *w > 0.0) {
            image = image.w(px(width as f32));
        }
        if let Some(height) = number(node, "height").filter(|h| *h > 0.0) {
            image = image.h(px(height as f32));
        }
        frame.child(image)
    }
}

fn set_field_text(field: &Field, text: String, window: &mut Window, cx: &mut App) {
    match field {
        Field::Line(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
        Field::Area(input) => input.update(cx, |input, cx| input.set_value(text, window, cx)),
    }
}

fn label(node: &Value, c: &ControlColours) -> Div {
    let label = div().min_w_0().max_w_full();
    let label = match text(node, "style") {
        "heading" => label
            .font_weight(FontWeight::BOLD)
            .text_size(px(HEADING_TEXT)),
        "small" => label.text_size(px(SMALL_TEXT)),
        "muted" => label.text_color(rgba(c.muted)),
        _ => label,
    };
    let label = if flag(node, "wrap") {
        label.w_full()
    } else {
        label.truncate()
    };
    label.child(shared(node, "text"))
}

impl Render for PluginSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let tree = self.tree.clone();
        let body = tree.map(|tree| self.widget(&tree, true, window, cx));
        let picker = self.colours.as_ref().map(|(picker, _)| picker.clone());
        let release: WeakEntity<Self> = cx.weak_entity();
        let released = move |cx: &mut App| {
            let _ = release.update(cx, |this, _| this.pressed = None);
        };
        let released_outside = released.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .flex_shrink_0()
            .text_size(px(BODY_TEXT))
            .text_color(rgba(c.text))
            .text_align_for(program_direction(cx))
            .on_mouse_up(gpui::MouseButton::Left, move |_, _, cx| released(cx))
            .on_mouse_up_out(gpui::MouseButton::Left, move |_, _, cx| {
                released_outside(cx);
            })
            .children(body)
            .children(picker)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, VisualTestContext, point};

    use super::*;

    type Sent = Rc<RefCell<Vec<Map<String, Value>>>>;

    fn open_surface(
        tree: Value,
        cx: &mut TestAppContext,
    ) -> (Entity<PluginSurface>, Sent, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
        });
        let sent = Sent::default();
        let events = sent.clone();
        let (surface, cx) = cx.add_window_view(|_, cx| {
            let send = Rc::new(move |event, _: &mut App| events.borrow_mut().push(event));
            let mut surface = PluginSurface::new(PathBuf::new(), send);
            surface.set_tree(Some(Arc::new(tree)), cx);
            surface
        });
        cx.run_until_parked();
        (surface, sent, cx)
    }

    #[gpui::test]
    fn leaving_a_field_sends_only_what_the_user_typed(cx: &mut TestAppContext) {
        let tree = json!({"kind": "column", "children": [
            {"kind": "time", "id": "at", "value": 1234},
            {"kind": "number", "id": "scale", "value": 2.5},
        ]});
        let (surface, sent, cx) = open_surface(tree, cx);
        surface.update_in(cx, |surface, window, cx| {
            for (widget, typed) in [("at", "0:00:01.23"), ("scale", "2"), ("scale", "3")] {
                let left = InputEvent::Blur;
                surface.typed(widget, &left, typed.to_owned(), false, window, cx);
            }
        });
        assert_eq!(
            Value::from(sent.borrow().clone()),
            json!([{"kind": "change", "widget": "scale", "value": 3}])
        );
    }

    #[gpui::test]
    fn a_picked_colour_outlives_a_render_by_the_plugin(cx: &mut TestAppContext) {
        let tree = || json!({"kind": "colour", "id": "fill", "value": "&H010203&"});
        let (surface, sent, cx) = open_surface(tree(), cx);
        surface.update(cx, |surface, cx| {
            surface.colour_edit = Some(ColourEdit {
                widget: "fill".to_owned(),
                before: "&H010203&".to_owned(),
                alpha: false,
            });
            let picked = ass_colour("&H040506&");
            surface.colour_picked(&ColourPopoverEvent::Preview(picked), cx);
            surface.set_tree(Some(Arc::new(tree())), cx);
            surface.colour_picked(&ColourPopoverEvent::Accept(picked), cx);
        });
        assert_eq!(
            Value::from(sent.borrow().clone()),
            json!([{"kind": "change", "widget": "fill", "value": "&H040506&"}])
        );
    }

    #[gpui::test]
    fn a_long_list_in_a_small_plugin_window_opens_beside_it(cx: &mut TestAppContext) {
        let options: Vec<Value> = (1..=60)
            .map(|n| json!({"value": n.to_string(), "text": format!("Option {n}")}))
            .collect();
        let tree = json!({"kind": "dropdown", "id": "pick", "options": options, "value": "1"});
        let (_, sent, small) = open_surface(tree, cx);
        small.simulate_resize(gpui::size(px(200.0), px(60.0)));
        small.run_until_parked();
        let before = small.windows();
        small.simulate_click(point(px(20.0), px(12.0)), gpui::Modifiers::default());
        small.run_until_parked();
        let list = small.windows().into_iter().find(|w| !before.contains(w));
        let list = list.expect("the list has its own window");
        let mut list = VisualTestContext::from_window(list, small);
        assert!(list.update(|window, _| window.viewport_size().height) > px(400.0));
        list.simulate_keystrokes("end enter");
        small.run_until_parked();
        assert_eq!(small.windows().len(), before.len(), "the list closed");
        assert_eq!(
            Value::from(sent.borrow().clone()),
            json!([{"kind": "change", "widget": "pick", "value": "60"}])
        );
    }
}
