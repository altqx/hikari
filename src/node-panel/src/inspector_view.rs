use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, ScrollHandle, SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_dock::{BasePanel, Panel, PanelEvent};
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use serde_json::{Map, Value, json};

use crate::controller::{FormFieldRow, FormModel, FormTagRow, InspectorModel, WiredInputRow};
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, tr, tr_args, tr_count};
use crate::widgets::{
    BorderPx as _, CONTROL_HEIGHT, Menu, MenuKey, Pal, RADIUS, TextInput, TextKey, alpha, button,
    code_spans, combo, icon, menu_popup, port_marker, tool_button,
};

pub const PANEL_NODE_INSPECTOR: &str = "NodeInspector";

#[derive(Clone, Copy)]
struct FieldColumns<'a> {
    label_width: f32,
    trail_width: f32,
    list_type: &'a str,
}

const SMALL_CONTROL: f32 = 22.0;
const DRAG_DISTANCE: f32 = 10.0;
const PIXELS_PER_STEP: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Scrub {
    value: f64,
    blank: bool,
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
    fine: f64,
    decimals: usize,
}

impl Scrub {
    fn clamped(&self, v: f64) -> f64 {
        let v = self.min.map_or(v, |m| v.max(m));
        self.max.map_or(v, |m| v.min(m))
    }

    fn rounded(&self, v: f64) -> f64 {
        let p = 10f64.powi(self.decimals as i32);
        (v * p).round() / p
    }

    fn shown(&self, v: f64) -> String {
        let s = format!("{:.*}", self.decimals, self.rounded(v));
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s
        }
    }

    fn base(&self) -> f64 {
        if self.blank {
            self.min.unwrap_or(0.0)
        } else {
            self.value
        }
    }
}

/// Where a typed or scrubbed number goes.
#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Whole,
    Index(usize),
}

/// The control being edited by keystrokes or a drag.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Name,
    Text {
        field: String,
        live: bool,
        mono: bool,
    },
    Colour(String),
    Font(String),
    Style(String),
    Code(String),
    Scrub {
        field: String,
        slot: Slot,
        typed: bool,
    },
    ListItem {
        field: String,
        index: usize,
        number: bool,
    },
    TagScrub {
        field: String,
        row: usize,
        slot: Slot,
    },
    TagText {
        field: String,
        row: usize,
        live: bool,
    },
    TagColour {
        field: String,
        row: usize,
    },
    TagDrawing {
        field: String,
        row: usize,
    },
}

struct Editing {
    target: Target,
    input: TextInput,
    retyped: bool,
    scrub: Option<Scrub>,
}

struct ScrubDrag {
    target: Target,
    scrub: Scrub,
    press_x: Pixels,
    scrubbing: bool,
}

struct SliderDrag {
    field: String,
    min: f64,
    max: f64,
    alpha: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum MenuTarget {
    Choice(String),
    Style(String),
    TagChoice(String, usize),
    TagStyle(String, usize),
}

/// The Node panel of Node effects mode: the selected nodes' fields and last-run values
/// (`NodeInspector.qml`, `NodeFieldEditor.qml`, `NodeTagListEditor.qml`).
pub struct NodeInspectorView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    editing: Option<Editing>,
    drag: Option<ScrubDrag>,
    slider: Option<SliderDrag>,
    name_refusal: String,
    refusals: HashMap<String, String>,
    menu: Option<Menu>,
    menu_target: Option<MenuTarget>,
    probes: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    selection: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for NodeInspectorView {}

fn label_text(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut c = spaced.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn milliseconds(cx: &App, ms: f64) -> String {
    let n = if ms < 10.0 {
        format!("{ms:.2}")
    } else {
        format!("{}", ms.round())
    };
    tr_args(cx, "node-effects-ms-128e54c8", &[&n])
}

fn number_of(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        _ => 0.0,
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn number_value(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn is_hex_colour(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn hex_rgba(s: &str) -> Option<gpui::Rgba> {
    if !is_hex_colour(s) {
        return None;
    }
    let n = u32::from_str_radix(&s[1..], 16).ok()?;
    Some(gpui::rgb(n))
}

fn fade7_values(v: Option<&Value>) -> Vec<f64> {
    match v.and_then(Value::as_array) {
        Some(a) if a.len() == 7 => a.iter().map(|x| number_of(Some(x))).collect(),
        _ => vec![255.0, 0.0, 255.0, 0.0, 300.0, 700.0, 1000.0],
    }
}

fn point_values(v: Option<&Value>) -> Vec<f64> {
    match v.and_then(Value::as_array) {
        Some(a) if a.len() == 2 => a.iter().map(|x| number_of(Some(x))).collect(),
        _ => vec![0.0, 0.0],
    }
}

fn scrubbed(kind: &str) -> bool {
    matches!(kind, "Number" | "Integer" | "Time" | "Alpha")
}

fn slid(f: &FormFieldRow) -> bool {
    f.kind == "Alpha" || (f.minimum == Some(0.0) && f.maximum == Some(1.0))
}

fn wired(f: &FormFieldRow) -> bool {
    !f.from.is_empty()
}

impl NodeInspectorView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let effects = NodeEffects::global(cx);
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.subscribe(&effects, |this, _, event: &NodeEffectsEvent, cx| {
                if *event == NodeEffectsEvent::Changed {
                    this.graph_changed(cx);
                }
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                this.finish_edit(cx);
            }),
        ];
        Self {
            effects,
            focus,
            scroll: ScrollHandle::new(),
            editing: None,
            drag: None,
            slider: None,
            name_refusal: String::new(),
            refusals: HashMap::new(),
            menu: None,
            menu_target: None,
            probes: Rc::new(RefCell::new(HashMap::new())),
            selection: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    fn graph_changed(&mut self, cx: &mut Context<Self>) {
        let selection = self.effects.read(cx).controller().selection().to_vec();
        if selection != self.selection {
            self.selection = selection;
            self.effects
                .update(cx, |e, cx| e.controller_mut(cx).cancel_pick());
            self.name_refusal.clear();
            self.refusals.clear();
            self.editing = None;
            self.menu = None;
        }
        cx.notify();
    }

    fn editable(&self, cx: &App) -> bool {
        let c = self.effects.read(cx).controller();
        c.editable() && !c.newer_format()
    }

    fn models(&self, cx: &App) -> (Option<InspectorModel>, Option<FormModel>) {
        let e = self.effects.read(cx);
        match e.document(cx) {
            Some(doc) => (e.controller().inspector(doc), e.controller().form(doc)),
            None => (None, None),
        }
    }

    fn field(&self, name: &str, cx: &App) -> Option<FormFieldRow> {
        self.models(cx)
            .1?
            .fields
            .into_iter()
            .find(|f| f.name == name)
    }

    fn apply(&mut self, name: &str, value: Value, cx: &mut Context<Self>) -> bool {
        let refusal = self
            .effects
            .read(cx)
            .controller()
            .field_refusal(name, &value)
            .unwrap_or_default();
        let ok = refusal.is_empty();
        self.refusals.insert(name.to_owned(), refusal);
        if ok {
            let name = name.to_owned();
            self.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| c.set_selected_field(&name, &value, s));
            });
        }
        cx.notify();
        ok
    }

    fn apply_typed(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            self.reset(name, cx);
        } else {
            self.apply(name, Value::String(text.to_owned()), cx);
        }
    }

    fn reset(&mut self, name: &str, cx: &mut Context<Self>) {
        self.refusals.remove(name);
        let name = name.to_owned();
        self.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, s| c.reset_selected_field(&name, s));
        });
        cx.notify();
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        self.effects.update(cx, |e, cx| e.commit(cx));
    }

    fn go_to(&mut self, node: &str, cx: &mut Context<Self>) {
        let node = node.to_owned();
        self.effects.update(cx, |e, cx| {
            e.controller_mut(cx).set_selection(vec![node.clone()]);
            e.request(NodeEffectsEvent::Changed, cx);
            e.request(NodeEffectsEvent::CentreOn(node), cx);
        });
    }

    fn with_slot(base: &[f64], slot: &Slot, v: Value) -> Value {
        let mut out: Vec<Value> = base.iter().map(|x| number_value(*x)).collect();
        if let Slot::Index(i) = slot
            && *i < out.len()
        {
            out[*i] = v;
        }
        Value::Array(out)
    }

    fn tag_rows(f: &FormFieldRow) -> Vec<Map<String, Value>> {
        f.value
            .as_ref()
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|r| {
                        let mut m = Map::new();
                        m.insert("tag".into(), r.get("tag").cloned().unwrap_or(Value::Null));
                        m.insert(
                            "value".into(),
                            r.get("value").cloned().unwrap_or(Value::Null),
                        );
                        m.insert(
                            "input".into(),
                            Value::Bool(r.get("input").and_then(Value::as_bool).unwrap_or(false)),
                        );
                        m
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn apply_tags(
        &mut self,
        field: &str,
        rows: Vec<Map<String, Value>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = Value::Array(rows.into_iter().map(Value::Object).collect());
        self.apply(field, value, cx)
    }

    fn set_tag_value(&mut self, field: &str, row: usize, value: Value, cx: &mut Context<Self>) {
        let Some(f) = self.field(field, cx) else {
            return;
        };
        let mut rows = Self::tag_rows(&f);
        if let Some(r) = rows.get_mut(row) {
            r.insert("value".into(), value);
            self.apply_tags(field, rows, cx);
        }
    }

    fn tag_row_value(&self, field: &str, row: usize, cx: &App) -> Option<FormTagRow> {
        self.field(field, cx)?.tag_rows.get(row).cloned()
    }

    fn set_tag(&mut self, field: &str, row: usize, tag: &str, cx: &mut Context<Self>) {
        let Some(f) = self.field(field, cx) else {
            return;
        };
        let mut rows = Self::tag_rows(&f);
        if row >= rows.len() {
            return;
        }
        let meta = self.effects.read(cx).controller().tag_field_meta(tag);
        let clash = rows.iter().enumerate().any(|(i, r)| {
            i != row
                && r.get("input").and_then(Value::as_bool) == Some(true)
                && r.get("tag").and_then(Value::as_str) == Some(tag)
        });
        let input = rows[row]
            .get("input")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && !clash;
        let mut next = Map::new();
        next.insert("tag".into(), Value::String(tag.to_owned()));
        next.insert("value".into(), meta.map_or(json!(0), |m| m.value));
        next.insert("input".into(), Value::Bool(input));
        rows[row] = next;
        self.apply_tags(field, rows, cx);
        self.commit(cx);
    }

    fn duplicate_input(f: &FormFieldRow, row: usize) -> bool {
        let Some(r) = f.tag_rows.get(row) else {
            return false;
        };
        f.tag_rows
            .iter()
            .enumerate()
            .any(|(i, o)| i != row && o.input && o.meta.tag == r.meta.tag)
    }

    fn toggle_tag_input(&mut self, field: &str, row: usize, cx: &mut Context<Self>) {
        let Some(f) = self.field(field, cx) else {
            return;
        };
        let mut rows = Self::tag_rows(&f);
        let Some(r) = rows.get(row) else {
            return;
        };
        let want = !r.get("input").and_then(Value::as_bool).unwrap_or(false);
        if want && Self::duplicate_input(&f, row) {
            return;
        }
        rows[row].insert("input".into(), Value::Bool(want));
        self.apply_tags(field, rows, cx);
        self.commit(cx);
    }

    fn remove_tag(&mut self, field: &str, row: usize, cx: &mut Context<Self>) {
        let Some(f) = self.field(field, cx) else {
            return;
        };
        let mut rows = Self::tag_rows(&f);
        if row < rows.len() {
            rows.remove(row);
            self.apply_tags(field, rows, cx);
            self.commit(cx);
        }
    }

    fn add_tag(&mut self, field: &str, cx: &mut Context<Self>) {
        let Some(f) = self.field(field, cx) else {
            return;
        };
        let mut rows = Self::tag_rows(&f);
        let meta = self.effects.read(cx).controller().tag_field_meta("frz");
        let mut next = Map::new();
        next.insert("tag".into(), Value::String("frz".into()));
        next.insert("value".into(), meta.map_or(json!(0), |m| m.value));
        next.insert("input".into(), Value::Bool(false));
        rows.push(next);
        self.apply_tags(field, rows, cx);
        self.commit(cx);
    }

    fn scrub_edited(&mut self, target: &Target, v: f64, cx: &mut Context<Self>) {
        match target {
            Target::Scrub { field, slot, .. } => {
                let Some(f) = self.field(field, cx) else {
                    return;
                };
                let value = match (slot, f.kind.as_str()) {
                    (Slot::Whole, _) => number_value(v),
                    (Slot::Index(_), "Fade7") => Self::with_slot(
                        &fade7_values(f.value.as_ref()),
                        slot,
                        number_value(v.round()),
                    ),
                    (Slot::Index(_), _) => {
                        Self::with_slot(&point_values(f.value.as_ref()), slot, number_value(v))
                    }
                };
                self.apply(field, value, cx);
            }
            Target::TagScrub { field, row, slot } => {
                let Some(r) = self.tag_row_value(field, *row, cx) else {
                    return;
                };
                let value = match slot {
                    Slot::Whole => {
                        if matches!(r.meta.kind.as_str(), "Integer" | "Alpha") {
                            number_value(v.round())
                        } else {
                            number_value(v)
                        }
                    }
                    Slot::Index(i) => {
                        let mut a: Vec<f64> = r
                            .value
                            .as_array()
                            .map(|a| a.iter().map(|x| number_of(Some(x))).collect())
                            .unwrap_or_default();
                        let want = match r.meta.kind.as_str() {
                            "Fade7" => 7,
                            "Clip" => 4,
                            _ => 2,
                        };
                        if a.len() != want {
                            a = if want == 7 {
                                fade7_values(None)
                            } else {
                                vec![0.0; want]
                            };
                        }
                        let v = if r.meta.kind == "Fade7" { v.round() } else { v };
                        if *i < a.len() {
                            a[*i] = v;
                        }
                        Value::Array(a.into_iter().map(number_value).collect())
                    }
                };
                self.set_tag_value(field, *row, value, cx);
            }
            _ => {}
        }
    }

    fn step_by(
        &mut self,
        target: &Target,
        scrub: Scrub,
        count: f64,
        fine: bool,
        cx: &mut Context<Self>,
    ) {
        let next = scrub.rounded(
            scrub.clamped(scrub.base() + count * if fine { scrub.fine } else { scrub.step }),
        );
        if next != scrub.value || scrub.blank {
            self.scrub_edited(target, next, cx);
        }
    }

    fn start_edit(
        &mut self,
        target: Target,
        text: String,
        scrub: Option<Scrub>,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_edit(cx);
        let input = if select_all {
            TextInput::selected_all(text)
        } else {
            TextInput::new(text)
        };
        self.editing = Some(Editing {
            target,
            input,
            retyped: false,
            scrub,
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn finish_edit(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.editing.take() else {
            return;
        };
        let text = ed.input.text.clone();
        match &ed.target {
            Target::Name => self.finish_name(&text, cx),
            Target::Text { .. }
            | Target::Code(_)
            | Target::ListItem { .. }
            | Target::TagText { .. }
            | Target::TagDrawing { .. } => self.commit(cx),
            Target::Colour(field) | Target::Font(field) => {
                let current = self
                    .field(field, cx)
                    .map(|f| text_of(f.value.as_ref()))
                    .unwrap_or_default();
                if text != current && self.apply(field, Value::String(text), cx) {
                    self.commit(cx);
                }
            }
            Target::Style(field) => {
                if self.apply(field, Value::String(text), cx) {
                    self.commit(cx);
                }
            }
            Target::TagColour { field, row } => {
                let current = self
                    .tag_row_value(field, *row, cx)
                    .map(|r| text_of(Some(&r.value)))
                    .unwrap_or_default();
                if is_hex_colour(&text) && text != current {
                    self.set_tag_value(field, *row, Value::String(text), cx);
                    self.commit(cx);
                }
            }
            Target::Scrub { field, slot, typed } => {
                if ed.retyped && *typed {
                    match slot {
                        Slot::Whole => self.apply_typed(field, &text, cx),
                        Slot::Index(_) => {
                            let t = text.trim();
                            let v = t
                                .parse::<f64>()
                                .ok()
                                .filter(|_| !t.is_empty())
                                .map_or_else(|| Value::String(text.clone()), number_value);
                            if let Some(f) = self.field(field, cx) {
                                let value =
                                    Self::with_slot(&point_values(f.value.as_ref()), slot, v);
                                self.apply(field, value, cx);
                            }
                        }
                    }
                }
                self.commit(cx);
            }
            Target::TagScrub { .. } => {
                if ed.retyped
                    && let Ok(n) = text.trim().parse::<f64>()
                    && !text.trim().is_empty()
                {
                    self.scrub_edited(&ed.target, n, cx);
                }
                self.commit(cx);
            }
        }
        cx.notify();
    }

    fn finish_name(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(id) = self
            .effects
            .read(cx)
            .controller()
            .selected()
            .map(str::to_owned)
        else {
            return;
        };
        if text == id {
            return;
        }
        self.name_refusal = self
            .effects
            .read(cx)
            .controller()
            .node_name_refusal(&id, text)
            .unwrap_or_default();
        if self.name_refusal.is_empty() {
            let to = text.to_owned();
            self.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| c.rename_node(&id, &to, s));
            });
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if let Some(m) = self.menu.as_mut() {
            match m.handle_key(ks) {
                MenuKey::Close => self.menu = None,
                MenuKey::Pick(id) => {
                    self.menu = None;
                    self.pick_menu(&id, window, cx);
                }
                MenuKey::Handled => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(ed) = self.editing.as_mut() else {
            if dispatch_global_key(ks, window, cx) {
                cx.stop_propagation();
            }
            return;
        };
        let code = matches!(ed.target, Target::Code(_));
        if code && ks.key == "enter" && !ks.modifiers.control {
            ed.input.insert("\n");
            let text = ed.input.text.clone();
            if let Target::Code(field) = ed.target.clone() {
                self.apply(&field, Value::String(text), cx);
            }
            cx.stop_propagation();
            return;
        }
        if code && (ks.key == "up" || ks.key == "down") {
            ed.input.move_line(ks.key == "down");
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if code && ks.key == "tab" {
            ed.input.insert("    ");
            let text = ed.input.text.clone();
            if let Target::Code(field) = ed.target.clone() {
                self.apply(&field, Value::String(text), cx);
            }
            cx.stop_propagation();
            return;
        }
        let result = ed.input.handle_key_with_clipboard(ks, cx);
        let target = ed.target.clone();
        let scrub = ed.scrub;
        match result {
            TextKey::Edited => {
                ed.retyped = true;
                let text = ed.input.text.clone();
                match &target {
                    Target::Text {
                        field, live: true, ..
                    }
                    | Target::Code(field) => {
                        self.apply(field, Value::String(text), cx);
                    }
                    Target::ListItem {
                        field,
                        index,
                        number,
                    } => {
                        if let Some(f) = self.field(field, cx) {
                            let mut list = f
                                .value
                                .as_ref()
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let v = match text.trim().parse::<f64>() {
                                Ok(n) if *number && !text.trim().is_empty() => number_value(n),
                                _ => Value::String(text),
                            };
                            if *index < list.len() {
                                list[*index] = v;
                            }
                            self.apply(field, Value::Array(list), cx);
                        }
                    }
                    Target::TagText {
                        field,
                        row,
                        live: true,
                    } => {
                        self.set_tag_value(field, *row, Value::String(text), cx);
                    }
                    Target::TagDrawing { field, row } => {
                        let value = if text.is_empty() {
                            self.tag_row_value(field, *row, cx)
                                .and_then(|r| r.value.as_array().cloned())
                                .filter(|a| a.len() == 4)
                                .map_or(json!([0, 0, 0, 0]), Value::Array)
                        } else {
                            Value::String(text)
                        };
                        self.set_tag_value(field, *row, value, cx);
                    }
                    Target::Name => self.name_refusal.clear(),
                    _ => {}
                }
            }
            TextKey::Accept => {
                self.finish_edit(cx);
            }
            TextKey::Cancel => {
                let field = match &target {
                    Target::Scrub { field, .. } | Target::TagScrub { field, .. } => {
                        Some(field.clone())
                    }
                    _ => None,
                };
                if let Some(field) = field {
                    self.refusals.remove(&field);
                }
                self.editing = None;
            }
            TextKey::Up | TextKey::Down => {
                if let Some(s) = scrub {
                    let count = if result == TextKey::Up { 1.0 } else { -1.0 };
                    self.step_by(&target, s, count, ks.modifiers.shift, cx);
                    let shown = self.current_scrub(&target, cx).map(|s| s.shown(s.value));
                    if let (Some(ed), Some(t)) = (self.editing.as_mut(), shown) {
                        ed.input.set_text(t);
                    }
                }
            }
            TextKey::Ignored if !dispatch_global_key(ks, window, cx) => return,
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn current_scrub(&self, target: &Target, cx: &App) -> Option<Scrub> {
        match target {
            Target::Scrub { field, slot, .. } => {
                let f = self.field(field, cx)?;
                let v = match slot {
                    Slot::Whole => number_of(f.value.as_ref()),
                    Slot::Index(i) => {
                        if f.kind == "Fade7" {
                            fade7_values(f.value.as_ref())[*i]
                        } else {
                            point_values(f.value.as_ref())[*i]
                        }
                    }
                };
                Some(Scrub {
                    value: v,
                    blank: false,
                    min: None,
                    max: None,
                    step: 1.0,
                    fine: 0.1,
                    decimals: 3,
                })
            }
            _ => None,
        }
    }

    fn pick_menu(&mut self, id: &str, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.menu_target.take() else {
            return;
        };
        let Ok(index) = id.parse::<usize>() else {
            return;
        };
        match target {
            MenuTarget::Choice(field) => {
                if let Some(f) = self.field(&field, cx)
                    && let Some(c) = f.choices.get(index)
                {
                    self.apply(&field, Value::String(c.clone()), cx);
                }
            }
            MenuTarget::Style(field) => {
                if let Some(f) = self.field(&field, cx)
                    && let Some(c) = f.choices.get(index)
                    && self.apply(&field, Value::String(c.clone()), cx)
                {
                    self.commit(cx);
                }
            }
            MenuTarget::TagChoice(field, row) => {
                if let Some(f) = self.field(&field, cx)
                    && let Some(c) = f.choices.get(index).cloned()
                {
                    self.set_tag(&field, row, &c, cx);
                }
            }
            MenuTarget::TagStyle(field, row) => {
                if let Some(f) = self.field(&field, cx)
                    && let Some(c) = f.styles.get(index).cloned()
                {
                    self.set_tag_value(&field, row, Value::String(c), cx);
                    self.commit(cx);
                }
            }
        }
    }

    fn open_menu(
        &mut self,
        target: MenuTarget,
        key: &str,
        items: Vec<String>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.probes.borrow().get(key).copied().unwrap_or_default();
        self.menu = Some(Menu::combo_list("inspector-combo", items, bounds, current));
        self.menu_target = Some(target);
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(d) = self.drag.as_mut() {
            if ev.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let dx = ev.position.x - d.press_x;
            if !d.scrubbing && f32::from(dx).abs() < DRAG_DISTANCE {
                return;
            }
            d.scrubbing = true;
            let s = d.scrub;
            let steps = (f32::from(dx) / PIXELS_PER_STEP).round() as f64;
            let fine = ev.modifiers.shift;
            let next = s.rounded(s.clamped(s.base() + steps * if fine { s.fine } else { s.step }));
            let target = d.target.clone();
            self.scrub_edited(&target, next, cx);
            return;
        }
        if let Some(sl) = &self.slider {
            let key = format!("slider:{}", sl.field);
            let Some(b) = self.probes.borrow().get(&key).copied() else {
                return;
            };
            let t = (f32::from(ev.position.x - b.origin.x) / f32::from(b.size.width))
                .clamp(0.0, 1.0) as f64;
            let raw = sl.min + t * (sl.max - sl.min);
            let v = if sl.alpha {
                raw.round()
            } else {
                (raw * 100.0).round() / 100.0
            };
            let field = sl.field.clone();
            self.apply(&field, number_value(v), cx);
        }
    }

    fn mouse_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.drag.take() {
            if d.scrubbing {
                self.commit(cx);
            } else {
                let text = if d.scrub.blank {
                    String::new()
                } else {
                    d.scrub.shown(d.scrub.value)
                };
                self.start_edit(d.target, text, Some(d.scrub), true, window, cx);
            }
        }
        if self.slider.take().is_some() {
            self.commit(cx);
        }
        cx.notify();
    }
}

impl NodeInspectorView {
    fn probe(&self, key: String) -> impl IntoElement {
        let probes = Rc::clone(&self.probes);
        canvas(
            move |b, _, _| {
                probes.borrow_mut().insert(key, b);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn section(&self, text: String, detail: String, pal: &Pal, cx: &App) -> AnyElement {
        div()
            .w_full()
            .mt(px(12.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .type_role(TypeRole::BODY, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .child(SharedString::from(text)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(detail)),
            )
            .into_any_element()
    }

    fn is_editing(&self, target: &Target) -> bool {
        self.editing.as_ref().is_some_and(|e| e.target == *target)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_box(
        &self,
        id: String,
        target: Target,
        text: String,
        placeholder: String,
        mono: bool,
        refused: bool,
        enabled: bool,
        pal: &Pal,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let editing = self.editing.as_ref().filter(|e| e.target == target);
        let mut b = div()
            .id(SharedString::from(id))
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .min_w_0()
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .bg(pal.field)
            .border_px(px(if editing.is_some() || refused {
                2.0
            } else {
                1.0
            }))
            .border_color(if refused {
                pal.danger
            } else if editing.is_some() {
                pal.accent
            } else if enabled {
                pal.control
            } else {
                pal.disabled
            })
            .overflow_hidden()
            .type_role(TypeRole::SMALL, cx)
            .when(mono, |d| d.font_family(UiFont::mono_family(cx)));
        b = match editing {
            Some(ed) => b.child(ed.input.render(true, &placeholder, pal.text, pal)),
            None if text.is_empty() => b.child(
                div()
                    .text_color(pal.muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(placeholder)),
            ),
            None => b.child(
                div()
                    .text_color(if enabled { pal.text } else { pal.muted })
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(SharedString::from(text.clone())),
            ),
        };
        if enabled {
            b = b.cursor(CursorStyle::IBeam).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if !this.is_editing(&target) {
                        this.start_edit(target.clone(), text.clone(), None, false, window, cx);
                    }
                }),
            );
        }
        b
    }

    #[allow(clippy::too_many_arguments)]
    fn scrub_field(
        &self,
        id: String,
        target: Target,
        scrub: Scrub,
        placeholder: String,
        unit: String,
        refused: bool,
        enabled: bool,
        pal: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editing = self.editing.as_ref().filter(|e| e.target == target);
        let hovered_border = pal.text;
        let border = if refused {
            pal.danger
        } else if !enabled {
            pal.disabled
        } else if editing.is_some() {
            pal.accent
        } else {
            pal.control
        };
        let stepper = |dir: f64, target: Target, cx: &mut Context<Self>| {
            let hover = pal.hover;
            div()
                .id(SharedString::from(format!(
                    "{id}-{}",
                    if dir < 0.0 { "down" } else { "up" }
                )))
                .w(px(16.0))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS))
                .type_role(TypeRole::SMALL, cx)
                .text_color(if enabled { pal.muted } else { pal.disabled })
                .when(enabled, move |d| {
                    d.hover(move |s| s.bg(hover)).cursor_pointer()
                })
                .child(if dir < 0.0 { "‹" } else { "›" })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if enabled {
                            let current = this.live_scrub(&target, scrub, cx);
                            this.step_by(&target, current, dir, ev.modifiers.shift, cx);
                        }
                    }),
                )
        };
        let shown = if scrub.blank {
            placeholder.clone()
        } else {
            scrub.shown(scrub.value)
        };
        let middle = match editing {
            Some(ed) => div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(ed.input.render(true, "", pal.text, pal)),
            None => {
                let t = target.clone();
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(if scrub.blank || !enabled {
                        pal.muted
                    } else {
                        pal.text
                    })
                    .child(SharedString::from(shown))
                    .when(enabled, |d| {
                        d.cursor(CursorStyle::ResizeLeftRight).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.finish_edit(cx);
                                this.drag = Some(ScrubDrag {
                                    target: t.clone(),
                                    scrub,
                                    press_x: ev.position.x,
                                    scrubbing: false,
                                });
                            }),
                        )
                    })
            }
        };
        div()
            .id(SharedString::from(id.clone()))
            .h(px(CONTROL_HEIGHT))
            .w_full()
            .min_w(px(60.0))
            .px(px(1.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(RADIUS))
            .bg(pal.field)
            .border_1()
            .border_color(border)
            .when(enabled && editing.is_none() && !refused, move |d| {
                d.hover(move |s| s.border_color(hovered_border))
            })
            .type_role(TypeRole::SMALL, cx)
            .child(stepper(-1.0, target.clone(), cx))
            .child(middle)
            .when(!unit.is_empty(), |d| {
                d.child(
                    div()
                        .mr(px(2.0))
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(unit.clone())),
                )
            })
            .child(stepper(1.0, target, cx))
            .into_any_element()
    }

    fn live_scrub(&self, target: &Target, fallback: Scrub, cx: &App) -> Scrub {
        let mut s = fallback;
        if let Some(cur) = self.current_scrub(target, cx) {
            s.value = cur.value;
        }
        s
    }

    fn swatch(&self, value: &str, pal: &Pal) -> AnyElement {
        div()
            .size(px(CONTROL_HEIGHT))
            .flex_shrink_0()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(pal.line)
            .when_some(hex_rgba(value), |d, c| d.bg(c))
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn field_editor(
        &self,
        f: &FormFieldRow,
        insp: Option<&InspectorModel>,
        columns: FieldColumns<'_>,
        pal: &Pal,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let FieldColumns {
            label_width,
            trail_width,
            list_type,
        } = columns;
        let editable = self.editable(cx);
        let name = f.name.clone();
        let refusal = self.refusals.get(&name).cloned().unwrap_or_default();
        let shown_refusal = if refusal.is_empty() {
            f.problem.clone().unwrap_or_default()
        } else {
            refusal.clone()
        };
        let mixed = f.mixed;
        let mixed_text = tr(cx, "node-effects-mixed");
        let is_wired = wired(f);
        let port = f.kind == "Port";
        let random = insp.is_some_and(|i| i.random);
        let shows_new_seed = random && name == "seed" && !is_wired;
        let segmented = f.kind == "Choice" && f.choices.len() <= 4 && !is_wired && !port;
        let top_aligned = f.code || f.kind == "List" || f.kind == "Fade7";
        let choice_text = |i: usize, c: &str| {
            f.choice_items
                .get(i)
                .map(|it| it.label.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| label_text(c))
        };

        let editor: AnyElement = if is_wired || port {
            let mut row = div().w_full().flex().flex_row().items_center().gap(px(4.0));
            if is_wired {
                row = row.child(
                    div()
                        .h(px(SMALL_CONTROL))
                        .px(px(8.0))
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .rounded(px(RADIUS))
                        .bg(pal.raised)
                        .border_1()
                        .border_color(pal.line)
                        .when(!f.port_type.is_empty(), |d| {
                            d.child(port_marker(&f.port_type, false, pal))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .font_family(UiFont::mono_family(cx))
                                .type_role(TypeRole::SMALL, cx)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(f.from.clone())),
                        ),
                );
            } else {
                row = row.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(tr(cx, "node-effects-not-wired"))),
                );
            }
            row = row.child(div().flex_1());
            if is_wired {
                let from = f.from_node.clone().unwrap_or_default();
                let disconnect = name.clone();
                row = row
                    .child(
                        tool_button(
                            SharedString::from(format!("goto-{name}")),
                            "go-to-selection",
                            None,
                            true,
                            false,
                            pal,
                            window,
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(&from, cx)),
                        ),
                    )
                    .child(
                        tool_button(
                            SharedString::from(format!("disc-{name}")),
                            "node-disconnect",
                            None,
                            editable,
                            false,
                            pal,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                let node = this
                                    .effects
                                    .read(cx)
                                    .controller()
                                    .selected()
                                    .unwrap_or("")
                                    .to_owned();
                                let port = disconnect.clone();
                                this.effects.update(cx, |e, cx| {
                                    e.with_document(cx, |c, s| c.disconnect_input(&node, &port, s));
                                });
                            },
                        )),
                    );
            }
            row.into_any_element()
        } else if f.code {
            let target = Target::Code(name.clone());
            let editing = self.editing.as_ref().filter(|e| e.target == target);
            let text = text_of(f.value.as_ref());
            let placeholder = f.placeholder.clone().unwrap_or_default();
            let compact = name == "path_expression";
            let lines = text.lines().count().max(1) as f32;
            let natural = lines * 16.0 + 12.0;
            let height = if compact {
                natural.clamp(60.0, 120.0)
            } else {
                natural.max(120.0)
            };
            let body = match editing {
                Some(ed) => ed.input.render_lines(true, &placeholder, pal.text, pal),
                None => {
                    TextInput::new(text.clone()).render_lines(false, &placeholder, pal.text, pal)
                }
            };
            let t = target.clone();
            div()
                .id(SharedString::from(format!("code-{name}")))
                .w_full()
                .h(px(height))
                .px(px(6.0))
                .py(px(6.0))
                .rounded(px(RADIUS))
                .bg(pal.field)
                .border_px(px(if editing.is_some() { 2.0 } else { 1.0 }))
                .border_color(if editing.is_some() {
                    pal.accent
                } else {
                    pal.control
                })
                .font_family(UiFont::mono_family(cx))
                .type_role(TypeRole::SMALL, cx)
                .overflow_hidden()
                .cursor(CursorStyle::IBeam)
                .child(body)
                .when(editable, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            if !this.is_editing(&t) {
                                this.start_edit(t.clone(), text.clone(), None, false, window, cx);
                            }
                        }),
                    )
                })
                .into_any_element()
        } else if f.kind == "TagList" {
            self.tag_list(f, pal, window, cx)
        } else if f.kind == "List" {
            let values = f
                .value
                .as_ref()
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut col = div().w_full().flex().flex_col().gap(px(4.0));
            for (i, v) in values.iter().enumerate() {
                let text = text_of(Some(v));
                let mut row = div().w_full().flex().flex_row().items_center().gap(px(4.0));
                if list_type == "colour" {
                    row = row.child(self.swatch(&text, pal));
                }
                let remove = name.clone();
                row = row
                    .child(self.text_box(
                        format!("list-{name}-{i}"),
                        Target::ListItem {
                            field: name.clone(),
                            index: i,
                            number: list_type == "number",
                        },
                        text,
                        String::new(),
                        true,
                        false,
                        editable,
                        pal,
                        cx,
                    ))
                    .child(
                        tool_button(
                            SharedString::from(format!("list-remove-{name}-{i}")),
                            "remove",
                            None,
                            editable,
                            false,
                            pal,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                if let Some(f) = this.field(&remove, cx) {
                                    let mut list = f
                                        .value
                                        .as_ref()
                                        .and_then(Value::as_array)
                                        .cloned()
                                        .unwrap_or_default();
                                    if i < list.len() {
                                        list.remove(i);
                                    }
                                    this.apply(&remove, Value::Array(list), cx);
                                }
                            },
                        )),
                    );
                col = col.child(row);
            }
            let add = name.clone();
            let list_type = list_type.to_owned();
            col.child(
                div().child(
                    tool_button(
                        SharedString::from(format!("list-add-{name}")),
                        "add",
                        Some(tr(cx, "node-effects-add-value").into()),
                        editable,
                        false,
                        pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if let Some(f) = this.field(&add, cx) {
                                let mut list = f
                                    .value
                                    .as_ref()
                                    .and_then(Value::as_array)
                                    .cloned()
                                    .unwrap_or_default();
                                list.push(match list_type.as_str() {
                                    "colour" => json!("#FFFFFF"),
                                    "number" => json!(0),
                                    _ => json!(""),
                                });
                                this.apply(&add, Value::Array(list), cx);
                            }
                        },
                    )),
                ),
            )
            .into_any_element()
        } else if f.kind == "Fade7" {
            let vals = fade7_values(f.value.as_ref());
            let cell =
                |i: usize, unit: String, scrub: Scrub, this: &Self, cx: &mut Context<Self>| {
                    this.scrub_field(
                        format!("fade-{name}-{i}"),
                        Target::Scrub {
                            field: name.clone(),
                            slot: Slot::Index(i),
                            typed: false,
                        },
                        scrub,
                        if mixed {
                            mixed_text.clone()
                        } else {
                            String::new()
                        },
                        unit,
                        false,
                        editable,
                        pal,
                        cx,
                    )
                };
            let mut col = div().w_full().flex().flex_col().gap(px(4.0));
            let mut alphas = div().w_full().flex().flex_row().gap(px(4.0));
            for (i, &value) in vals.iter().enumerate().take(3) {
                let s = Scrub {
                    value,
                    blank: mixed,
                    min: Some(0.0),
                    max: Some(255.0),
                    step: 1.0,
                    fine: 0.1,
                    decimals: 0,
                };
                alphas =
                    alphas.child(
                        div()
                            .flex_1()
                            .child(cell(i, format!("a{}", i + 1), s, self, cx)),
                    );
            }
            col = col.child(alphas);
            for r in 0..2 {
                let mut row = div().w_full().flex().flex_row().gap(px(4.0));
                for c in 0..2 {
                    let slot = r * 2 + c;
                    let s = Scrub {
                        value: vals[slot + 3],
                        blank: mixed,
                        min: None,
                        max: None,
                        step: 10.0,
                        fine: 0.1,
                        decimals: 0,
                    };
                    row = row.child(div().flex_1().child(cell(
                        slot + 3,
                        format!("t{}", slot + 1),
                        s,
                        self,
                        cx,
                    )));
                }
                col = col.child(row);
            }
            col.into_any_element()
        } else if slid(f) {
            let alpha_kind = f.kind == "Alpha";
            let min = f.minimum.unwrap_or(0.0);
            let max = f.maximum.unwrap_or(1.0);
            let value = number_of(f.value.as_ref());
            let t = if max > min {
                ((value - min) / (max - min)).clamp(0.0, 1.0)
            } else {
                0.0
            } as f32;
            let key = format!("slider:{name}");
            let field = name.clone();
            let slider = div()
                .id(SharedString::from(key.clone()))
                .relative()
                .flex_1()
                .h(px(CONTROL_HEIGHT))
                .flex()
                .items_center()
                .child(self.probe(key.clone()))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(pal.control)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .w(gpui::relative(t))
                                .rounded(px(2.0))
                                .bg(if editable { pal.accent } else { pal.disabled }),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(CONTROL_HEIGHT / 2.0 - 8.0))
                        .left(gpui::relative(t))
                        .ml(px(-8.0))
                        .size(px(16.0))
                        .rounded_full()
                        .bg(pal.raised)
                        .border_1()
                        .border_color(pal.control),
                )
                .when(editable, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.finish_edit(cx);
                            this.slider = Some(SliderDrag {
                                field: field.clone(),
                                min,
                                max,
                                alpha: alpha_kind,
                            });
                            let fake = MouseMoveEvent {
                                position: ev.position,
                                pressed_button: Some(MouseButton::Left),
                                modifiers: ev.modifiers,
                            };
                            this.mouse_move(&fake, cx);
                        }),
                    )
                });
            let scrub = Scrub {
                value,
                blank: mixed,
                min: f.minimum,
                max: f.maximum,
                step: if alpha_kind { 1.0 } else { 0.01 },
                fine: if alpha_kind { 1.0 } else { 0.001 },
                decimals: if alpha_kind { 0 } else { 3 },
            };
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(slider)
                .child(div().w(px(72.0)).flex_shrink_0().child(self.scrub_field(
                    format!("value-{name}"),
                    Target::Scrub {
                        field: name.clone(),
                        slot: Slot::Whole,
                        typed: true,
                    },
                    scrub,
                    if mixed {
                        mixed_text.clone()
                    } else {
                        String::new()
                    },
                    String::new(),
                    !refusal.is_empty(),
                    editable,
                    pal,
                    cx,
                )))
                .into_any_element()
        } else if scrubbed(&f.kind) {
            let blank = mixed || f.value.as_ref().is_none_or(Value::is_null);
            let scrub = Scrub {
                value: number_of(f.value.as_ref()),
                blank,
                min: f.minimum,
                max: f.maximum,
                step: if f.kind == "Time" { 10.0 } else { 1.0 },
                fine: if f.kind == "Number" { 0.1 } else { 1.0 },
                decimals: if matches!(f.kind.as_str(), "Integer" | "Alpha") {
                    0
                } else {
                    3
                },
            };
            self.scrub_field(
                format!("value-{name}"),
                Target::Scrub {
                    field: name.clone(),
                    slot: Slot::Whole,
                    typed: true,
                },
                scrub,
                if mixed {
                    mixed_text.clone()
                } else if blank {
                    tr(cx, "node-effects-default")
                } else {
                    String::new()
                },
                f.unit.clone(),
                !refusal.is_empty(),
                editable,
                pal,
                cx,
            )
        } else if f.kind == "Bool" {
            let on = f.value.as_ref().and_then(Value::as_bool) == Some(true);
            let field = name.clone();
            div()
                .id(SharedString::from(format!("bool-{name}")))
                .size(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border_1()
                .border_color(if editable {
                    if on { pal.accent } else { pal.control }
                } else {
                    pal.disabled
                })
                .bg(if on && editable {
                    pal.accent
                } else {
                    pal.field
                })
                .when(on || mixed, |d| {
                    d.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(if editable {
                                pal.on_accent
                            } else {
                                pal.disabled
                            })
                            .child(if mixed { "–" } else { "✓" }),
                    )
                })
                .when(editable, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let next = mixed || !on;
                            this.apply(&field, Value::Bool(next), cx);
                        }))
                })
                .into_any_element()
        } else if segmented && self.segments_fit(f, label_width, trail_width, window, cx) {
            let current = if mixed {
                None
            } else {
                f.choices
                    .iter()
                    .position(|c| *c == text_of(f.value.as_ref()))
            };
            let mut group = div()
                .h(px(CONTROL_HEIGHT))
                .flex()
                .flex_row()
                .rounded(px(RADIUS))
                .border_1()
                .border_color(if editable { pal.control } else { pal.line });
            let n = f.choices.len();
            for (i, c) in f.choices.iter().enumerate() {
                let checked = current == Some(i);
                let field = name.clone();
                let value = c.clone();
                let raised = pal.raised;
                let mut cell = div()
                    .id(SharedString::from(format!("seg-{name}-{i}")))
                    .flex_1()
                    .h_full()
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(if editable { pal.text } else { pal.disabled })
                    .when(i > 0, |d| {
                        d.border_l_1()
                            .border_color(if editable { pal.control } else { pal.line })
                    })
                    .when(i == 0, |d| d.rounded_l(px(RADIUS - 1.0)))
                    .when(i + 1 == n, |d| d.rounded_r(px(RADIUS - 1.0)))
                    .child(SharedString::from(choice_text(i, c)));
                if checked {
                    cell = cell.bg(pal.select);
                } else if editable {
                    cell = cell
                        .hover(move |s| s.bg(alpha(raised, 0.6)))
                        .cursor_pointer();
                }
                if editable && !checked {
                    cell = cell.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.apply(&field, Value::String(value.clone()), cx);
                    }));
                }
                group = group.child(cell);
            }
            group.into_any_element()
        } else if f.kind == "Choice" {
            let current = f
                .choices
                .iter()
                .position(|c| *c == text_of(f.value.as_ref()));
            let shown = if mixed {
                mixed_text.clone()
            } else {
                current
                    .map(|i| choice_text(i, &f.choices[i]))
                    .unwrap_or_default()
            };
            let key = format!("choice:{name}");
            let items: Vec<String> = f
                .choices
                .iter()
                .enumerate()
                .map(|(i, c)| choice_text(i, c))
                .collect();
            let field = name.clone();
            let open =
                self.menu_target == Some(MenuTarget::Choice(name.clone())) && self.menu.is_some();
            div()
                .relative()
                .w_full()
                .child(
                    combo(
                        SharedString::from(key.clone()),
                        shown,
                        0.0,
                        editable,
                        open,
                        pal,
                    )
                    .w_full()
                    .when(f.mono, |d| d.font_family(UiFont::mono_family(cx)))
                    .when(editable, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_menu(
                                MenuTarget::Choice(field.clone()),
                                &key,
                                items.clone(),
                                current,
                                cx,
                            );
                        }))
                    }),
                )
                .child(self.probe(format!("choice:{name}")))
                .into_any_element()
        } else if f.kind == "Colour" {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            div()
                .w_full()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .child(self.swatch(&text, pal))
                .child(self.text_box(
                    format!("colour-{name}"),
                    Target::Colour(name.clone()),
                    text,
                    if mixed {
                        mixed_text.clone()
                    } else {
                        String::new()
                    },
                    true,
                    false,
                    editable,
                    pal,
                    cx,
                ))
                .into_any_element()
        } else if f.kind == "Point" {
            let vals = point_values(f.value.as_ref());
            let mut row = div().w_full().flex().flex_row().items_center().gap(px(4.0));
            for (i, &value) in vals.iter().enumerate().take(2) {
                let s = Scrub {
                    value,
                    blank: mixed,
                    min: None,
                    max: None,
                    step: 1.0,
                    fine: 0.1,
                    decimals: 3,
                };
                row = row.child(div().flex_1().child(self.scrub_field(
                    format!("point-{name}-{i}"),
                    Target::Scrub {
                        field: name.clone(),
                        slot: Slot::Index(i),
                        typed: true,
                    },
                    s,
                    if mixed {
                        mixed_text.clone()
                    } else {
                        String::new()
                    },
                    tr(
                        cx,
                        if i == 0 {
                            "node-effects-x"
                        } else {
                            "node-effects-y"
                        },
                    ),
                    !refusal.is_empty(),
                    editable,
                    pal,
                    cx,
                )));
            }
            let picking = self.effects.read(cx).controller().picking_point() == name;
            let field = name.clone();
            row.child(
                tool_button(
                    SharedString::from(format!("pick-{name}")),
                    "tool-crosshair",
                    None,
                    editable,
                    picking,
                    pal,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let field = field.clone();
                    this.effects.update(cx, |e, cx| {
                        let c = e.controller_mut(cx);
                        if c.picking_point() == field {
                            c.cancel_pick();
                        } else {
                            c.pick_point(&field);
                        }
                        e.request(NodeEffectsEvent::Changed, cx);
                    });
                })),
            )
            .into_any_element()
        } else if f.kind == "Style" {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            let key = format!("style:{name}");
            let items = f.choices.clone();
            let field = name.clone();
            let current = items.iter().position(|c| *c == text);
            div()
                .relative()
                .w_full()
                .flex()
                .flex_row()
                .child(self.text_box(
                    format!("style-{name}"),
                    Target::Style(name.clone()),
                    text,
                    String::new(),
                    false,
                    false,
                    editable,
                    pal,
                    cx,
                ))
                .child(
                    div()
                        .id(SharedString::from(format!("style-open-{name}")))
                        .absolute()
                        .right(px(6.0))
                        .top_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .text_color(pal.muted)
                        .child("⌄")
                        .when(editable, |d| {
                            d.cursor_pointer().on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.open_menu(
                                        MenuTarget::Style(field.clone()),
                                        &key,
                                        items.clone(),
                                        current,
                                        cx,
                                    );
                                },
                            ))
                        }),
                )
                .child(self.probe(format!("style:{name}")))
                .into_any_element()
        } else if f.kind == "Font" {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            self.text_box(
                format!("font-{name}"),
                Target::Font(name.clone()),
                text,
                if mixed {
                    mixed_text.clone()
                } else {
                    String::new()
                },
                false,
                false,
                editable,
                pal,
                cx,
            )
            .into_any_element()
        } else {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            self.text_box(
                format!("text-{name}"),
                Target::Text {
                    field: name.clone(),
                    live: true,
                    mono: f.mono,
                },
                text,
                if mixed {
                    mixed_text.clone()
                } else {
                    f.placeholder.clone().unwrap_or_default()
                },
                f.mono,
                false,
                editable,
                pal,
                cx,
            )
            .into_any_element()
        };

        let show_trail = !port
            && f.kind != "TagList"
            && trail_width > 0.0
            && !(segmented
                && self.segments_fit(f, label_width, trail_width, window, cx)
                && !self.segments_fit_beside_trail(f, label_width, trail_width, window, cx));
        let range_text = f.suffix.clone().unwrap_or_else(|| f.range.clone());
        let shows_range = scrubbed(&f.kind) && !is_wired && !slid(f) && !range_text.is_empty();
        let mut row = div()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .when(!top_aligned, |d| d.items_center());
        if f.kind != "TagList" {
            row = row.child(self.label_column(f, label_width, top_aligned, pal, cx));
        }
        row = row.child(div().flex_1().min_w_0().child(editor));
        if show_trail {
            let mut trail = div()
                .w(px(trail_width))
                .h(px(CONTROL_HEIGHT))
                .flex_shrink_0()
                .flex()
                .items_center();
            if shows_new_seed {
                let field = name.clone();
                trail = trail.child(
                    tool_button(
                        "node-new-seed",
                        "refresh",
                        None,
                        editable,
                        false,
                        pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            let seed = rand_seed();
                            this.apply(&field, json!(seed), cx);
                        },
                    )),
                );
            } else if shows_range && refusal.is_empty() {
                trail = trail.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(SharedString::from(range_text)),
                );
            }
            row = row.child(trail);
        }
        if !port && f.kind != "TagList" {
            let mut slot = div().size(px(CONTROL_HEIGHT)).flex_shrink_0();
            if f.changed && !is_wired {
                let field = name.clone();
                slot = slot.child(
                    tool_button(
                        SharedString::from(format!("reset-{name}")),
                        "undo",
                        None,
                        editable,
                        false,
                        pal,
                        window,
                        cx,
                    )
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.reset(&field, cx)),
                    ),
                );
            }
            row = row.child(slot);
        }

        let under = |text: String, colour| {
            div()
                .w_full()
                .pl(px(label_width + 8.0))
                .type_role(TypeRole::SMALL, cx)
                .text_color(colour)
                .child(SharedString::from(text))
        };
        let mut col = div().w_full().flex().flex_col().gap(px(4.0)).child(row);
        if let Some(note) = f.note.clone().filter(|n| !n.is_empty()) {
            col = col.child(under(note, pal.muted));
        }
        if !shown_refusal.is_empty() {
            col = col.child(under(shown_refusal, pal.danger));
        }
        if f.code && !self.effects.read(cx).controller().trusted() {
            col = col.child(under(
                tr(cx, "node-effects-nothing-runs-until-you-trust"),
                pal.muted,
            ));
        }
        if random && name == "seed" {
            let seed = insp.map_or(0, |i| i.graph_seed);
            col = col.child(under(
                tr_args(cx, "node-effects-graph-seed", &[&seed.to_string()]),
                pal.muted,
            ));
        }
        col.into_any_element()
    }

    fn segments_width(&self, f: &FormFieldRow, window: &Window, cx: &App) -> f32 {
        let widest = f
            .choices
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let t = f
                    .choice_items
                    .get(i)
                    .map(|it| it.label.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| label_text(c));
                measure(window, cx, &t, FontWeight::BOLD, false).ceil() + 20.0
            })
            .fold(0.0, f32::max);
        widest * f.choices.len() as f32 + 2.0
    }

    fn choice_room(&self, label_width: f32) -> f32 {
        let width = self
            .probes
            .borrow()
            .get("body")
            .map_or(300.0, |b| f32::from(b.size.width));
        width - label_width - CONTROL_HEIGHT - 16.0
    }

    fn segments_fit(
        &self,
        f: &FormFieldRow,
        label_width: f32,
        _trail: f32,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.segments_width(f, window, cx) <= self.choice_room(label_width)
    }

    fn segments_fit_beside_trail(
        &self,
        f: &FormFieldRow,
        label_width: f32,
        trail: f32,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.segments_width(f, window, cx) <= self.choice_room(label_width) - trail - 8.0
    }

    fn label_column(
        &self,
        f: &FormFieldRow,
        width: f32,
        top: bool,
        pal: &Pal,
        cx: &App,
    ) -> AnyElement {
        let title = label_text(f.label.as_deref().unwrap_or(&f.name));
        let mut inner = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .overflow_hidden()
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .child(SharedString::from(title)),
            );
        if f.label.is_some() {
            inner = inner.child(
                div()
                    .flex_shrink_0()
                    .font_family(UiFont::mono_family(cx))
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(f.name.clone())),
            );
        }
        div()
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .when(top, |d| d.mt(px(4.0)).h(px(16.0)))
            .child(
                div()
                    .size(px(6.0))
                    .flex_shrink_0()
                    .rounded(px(3.0))
                    .bg(if f.changed {
                        pal.accent
                    } else {
                        alpha(pal.accent, 0.0)
                    }),
            )
            .child(inner)
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn tag_list(
        &self,
        f: &FormFieldRow,
        pal: &Pal,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editable = self.editable(cx);
        let name = f.name.clone();
        let mut col = div().w_full().flex().flex_col().gap(px(6.0));
        for (i, r) in f.tag_rows.iter().enumerate() {
            let tag = r.meta.tag.clone();
            let kind = r.meta.kind.clone();
            let is_wired = !r.from.is_empty();
            let multi = !is_wired && matches!(kind.as_str(), "Point" | "Clip" | "Fade7");
            let key = format!("tagchoice:{name}:{i}");
            let current = f.choices.iter().position(|c| *c == tag);
            let items = f.choices.clone();
            let field = name.clone();
            let open = self.menu_target == Some(MenuTarget::TagChoice(name.clone(), i))
                && self.menu.is_some();
            let chooser = div()
                .relative()
                .w(px(74.0))
                .flex_shrink_0()
                .child(
                    combo(
                        SharedString::from(key.clone()),
                        tag.clone(),
                        74.0,
                        editable,
                        open,
                        pal,
                    )
                    .font_family(UiFont::mono_family(cx))
                    .when(editable, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_menu(
                                MenuTarget::TagChoice(field.clone(), i),
                                &key,
                                items.clone(),
                                current,
                                cx,
                            );
                        }))
                    }),
                )
                .child(self.probe(format!("tagchoice:{name}:{i}")));
            let value_el: AnyElement = if is_wired {
                let from = r.from_node.clone().unwrap_or_default();
                let node_port = tag.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .h(px(SMALL_CONTROL))
                            .px(px(6.0))
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .rounded(px(RADIUS))
                            .bg(pal.raised)
                            .border_1()
                            .border_color(pal.line)
                            .child(
                                div()
                                    .size(px(10.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .bg(pal.port(&r.meta.port_type)),
                            )
                            .child(
                                div()
                                    .font_family(UiFont::mono_family(cx))
                                    .type_role(TypeRole::SMALL, cx)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(r.from.clone())),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        tool_button(
                            SharedString::from(format!("tag-goto-{i}")),
                            "go-to-selection",
                            None,
                            true,
                            false,
                            pal,
                            window,
                            cx,
                        )
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(&from, cx)),
                        ),
                    )
                    .child(
                        tool_button(
                            SharedString::from(format!("tag-disc-{i}")),
                            "node-disconnect",
                            None,
                            editable,
                            false,
                            pal,
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                let node = this
                                    .effects
                                    .read(cx)
                                    .controller()
                                    .selected()
                                    .unwrap_or("")
                                    .to_owned();
                                let port = node_port.clone();
                                this.effects.update(cx, |e, cx| {
                                    e.with_document(cx, |c, s| c.disconnect_input(&node, &port, s));
                                });
                            },
                        )),
                    )
                    .into_any_element()
            } else if multi {
                div().h(px(CONTROL_HEIGHT)).into_any_element()
            } else if kind == "Colour" {
                let text = text_of(Some(&r.value));
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(self.swatch(&text, pal))
                    .child(self.text_box(
                        format!("tagcolour-{name}-{i}"),
                        Target::TagColour {
                            field: name.clone(),
                            row: i,
                        },
                        text,
                        String::new(),
                        true,
                        false,
                        editable,
                        pal,
                        cx,
                    ))
                    .into_any_element()
            } else if kind == "Style" {
                let text = text_of(Some(&r.value));
                let key = format!("tagstyle:{name}:{i}");
                let items = f.styles.clone();
                let current = items.iter().position(|c| *c == text);
                let field = name.clone();
                div()
                    .relative()
                    .w_full()
                    .child(self.text_box(
                        format!("tagstyle-{name}-{i}"),
                        Target::TagText {
                            field: name.clone(),
                            row: i,
                            live: false,
                        },
                        text,
                        String::new(),
                        false,
                        false,
                        editable,
                        pal,
                        cx,
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!("tagstyle-open-{i}")))
                            .absolute()
                            .right(px(6.0))
                            .top_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_color(pal.muted)
                            .child("⌄")
                            .when(editable, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        this.open_menu(
                                            MenuTarget::TagStyle(field.clone(), i),
                                            &key,
                                            items.clone(),
                                            current,
                                            cx,
                                        );
                                    },
                                ))
                            }),
                    )
                    .child(self.probe(format!("tagstyle:{name}:{i}")))
                    .into_any_element()
            } else if kind == "Text" || kind == "Font" {
                let text = text_of(Some(&r.value));
                self.text_box(
                    format!("tagtext-{name}-{i}"),
                    Target::TagText {
                        field: name.clone(),
                        row: i,
                        live: kind == "Text",
                    },
                    text,
                    String::new(),
                    kind == "Text",
                    false,
                    editable,
                    pal,
                    cx,
                )
                .into_any_element()
            } else {
                let s = Scrub {
                    value: number_of(Some(&r.value)),
                    blank: false,
                    min: r.meta.minimum,
                    max: r.meta.maximum,
                    step: 1.0,
                    fine: if kind == "Number" { 0.1 } else { 1.0 },
                    decimals: if matches!(kind.as_str(), "Integer" | "Alpha") {
                        0
                    } else {
                        3
                    },
                };
                self.scrub_field(
                    format!("tagvalue-{name}-{i}"),
                    Target::TagScrub {
                        field: name.clone(),
                        row: i,
                        slot: Slot::Whole,
                    },
                    s,
                    String::new(),
                    r.meta.unit.clone(),
                    false,
                    editable,
                    pal,
                    cx,
                )
            };
            let can_input = editable && (r.input || !Self::duplicate_input(f, i));
            let toggle = name.clone();
            let remove = name.clone();
            let row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(chooser)
                .child(div().flex_1().min_w_0().child(value_el))
                .child(
                    tool_button(
                        SharedString::from(format!("tag-input-{i}")),
                        "link",
                        None,
                        can_input,
                        false,
                        pal,
                        window,
                        cx,
                    )
                    .when(r.input, |d| d.border_2().border_color(pal.accent))
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.toggle_tag_input(&toggle, i, cx),
                    )),
                )
                .child(
                    tool_button(
                        SharedString::from(format!("tag-remove-{i}")),
                        "remove",
                        None,
                        editable,
                        false,
                        pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.remove_tag(&remove, i, cx),
                    )),
                );
            let mut row_col = div().w_full().flex().flex_col().gap(px(4.0)).child(row);
            if multi {
                let arr: Vec<f64> = r
                    .value
                    .as_array()
                    .map(|a| a.iter().map(|x| number_of(Some(x))).collect())
                    .unwrap_or_default();
                let cell = |slot: usize,
                            unit: String,
                            value: f64,
                            min: Option<f64>,
                            max: Option<f64>,
                            step: f64,
                            decimals: usize,
                            this: &Self,
                            cx: &mut Context<Self>| {
                    div().flex_1().child(this.scrub_field(
                        format!("tagmulti-{name}-{i}-{slot}"),
                        Target::TagScrub {
                            field: name.clone(),
                            row: i,
                            slot: Slot::Index(slot),
                        },
                        Scrub {
                            value,
                            blank: false,
                            min,
                            max,
                            step,
                            fine: 0.1,
                            decimals,
                        },
                        String::new(),
                        unit,
                        false,
                        editable,
                        pal,
                        cx,
                    ))
                };
                match kind.as_str() {
                    "Point" => {
                        let v = if arr.len() == 2 {
                            arr.clone()
                        } else {
                            vec![0.0, 0.0]
                        };
                        row_col = row_col.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .gap(px(4.0))
                                .child(cell(
                                    0,
                                    tr(cx, "node-effects-x"),
                                    v[0],
                                    None,
                                    None,
                                    1.0,
                                    3,
                                    self,
                                    cx,
                                ))
                                .child(cell(
                                    1,
                                    tr(cx, "node-effects-y"),
                                    v[1],
                                    None,
                                    None,
                                    1.0,
                                    3,
                                    self,
                                    cx,
                                )),
                        );
                    }
                    "Clip" => {
                        let v = if arr.len() == 4 {
                            arr.clone()
                        } else {
                            vec![0.0; 4]
                        };
                        for pair in 0..2 {
                            let a = pair * 2;
                            row_col = row_col.child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .gap(px(4.0))
                                    .child(cell(
                                        a,
                                        format!("x{}", pair + 1),
                                        v[a],
                                        None,
                                        None,
                                        1.0,
                                        3,
                                        self,
                                        cx,
                                    ))
                                    .child(cell(
                                        a + 1,
                                        format!("y{}", pair + 1),
                                        v[a + 1],
                                        None,
                                        None,
                                        1.0,
                                        3,
                                        self,
                                        cx,
                                    )),
                            );
                        }
                        let drawing = r.value.as_str().unwrap_or("").to_owned();
                        row_col = row_col.child(self.text_box(
                            format!("tagdrawing-{name}-{i}"),
                            Target::TagDrawing {
                                field: name.clone(),
                                row: i,
                            },
                            drawing,
                            tr(cx, "node-effects-drawing-commands"),
                            true,
                            false,
                            editable,
                            pal,
                            cx,
                        ));
                    }
                    _ => {
                        let v = if arr.len() == 7 {
                            arr.clone()
                        } else {
                            fade7_values(None)
                        };
                        let mut alphas = div().w_full().flex().flex_row().gap(px(4.0));
                        for (a, &value) in v.iter().enumerate().take(3) {
                            alphas = alphas.child(cell(
                                a,
                                format!("a{}", a + 1),
                                value,
                                Some(0.0),
                                Some(255.0),
                                1.0,
                                0,
                                self,
                                cx,
                            ));
                        }
                        row_col = row_col.child(alphas);
                        for r2 in 0..2 {
                            let mut times = div().w_full().flex().flex_row().gap(px(4.0));
                            for c2 in 0..2 {
                                let slot = r2 * 2 + c2;
                                times = times.child(cell(
                                    slot + 3,
                                    format!("t{}", slot + 1),
                                    v[slot + 3],
                                    None,
                                    None,
                                    10.0,
                                    0,
                                    self,
                                    cx,
                                ));
                            }
                            row_col = row_col.child(times);
                        }
                    }
                }
            }
            col = col.child(row_col);
        }
        let add = name.clone();
        col.child(
            div().child(
                tool_button(
                    "node-tag-add",
                    "add",
                    Some(tr(cx, "node-effects-add-a-tag").into()),
                    editable,
                    false,
                    pal,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.add_tag(&add, cx))),
            ),
        )
        .into_any_element()
    }
}

fn rand_seed() -> i64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    i64::from(nanos.wrapping_mul(2_654_435_761) % 1_000_000)
}

fn measure(window: &Window, cx: &App, text: &str, weight: FontWeight, mono: bool) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let ui = UiFont::current(cx);
    let size = f32::from(ui.role_size(TypeRole::SMALL));
    let mut font = gpui::font(if mono { ui.mono_family } else { ui.family });
    font.weight = weight;
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    f32::from(
        window
            .text_system()
            .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
            .width,
    )
}

impl Focusable for NodeInspectorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Panel for NodeInspectorView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(tr(cx, "node-effects-node"))
    }
}

impl BasePanel for NodeInspectorView {
    fn panel_name(&self) -> &'static str {
        PANEL_NODE_INSPECTOR
    }
}

impl Render for NodeInspectorView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = Pal::of(cx);
        let (insp, form) = self.models(cx);
        let count = form.as_ref().map_or(0, |f| f.count);
        let one = count == 1 && insp.is_some();
        let editable = self.editable(cx);
        let c = self.effects.read(cx).controller();
        let has_graph = c.has_graph();
        let graph_name = c.name();
        let node_count = c.nodes().len();
        let mut root = div()
            .id("node-inspector")
            .relative()
            .size_full()
            .bg(pal.panel)
            .type_role(TypeRole::BODY, cx)
            .text_color(pal.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.finish_edit(cx)),
            );
        if count == 0 {
            let mut col = div().size_full().p(px(12.0)).flex().flex_col().gap(px(4.0));
            if has_graph {
                col = col
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(graph_name)),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(pal.muted)
                            .child(SharedString::from(tr_count(
                                cx,
                                "node-effects-nodes-c6df613e",
                                node_count,
                                &[],
                            ))),
                    );
            }
            col = col.child(
                div()
                    .mt(px(8.0))
                    .text_color(pal.muted)
                    .child(SharedString::from(tr(
                        cx,
                        "node-effects-select-a-node-to-see",
                    ))),
            );
            return root.child(col).into_any_element();
        }
        let form = form.unwrap_or_else(unreachable_form);
        let fields = form.fields.clone();
        let wired_rows: Vec<WiredInputRow> = if one { form.wired.clone() } else { Vec::new() };
        let list_type = fields
            .iter()
            .find(|f| f.name == "type")
            .map(|f| text_of(f.value.as_ref()))
            .unwrap_or_default();

        let mut widest = 0.0f32;
        let mut probe = |text: &str, port: &str, extra: f32| {
            let mut w = measure(window, cx, text, FontWeight::NORMAL, false);
            if !port.is_empty() {
                w += 8.0 + measure(window, cx, port, FontWeight::NORMAL, true);
            }
            widest = widest.max(w.ceil().min(110.0) + extra);
        };
        for f in &fields {
            let port = if f.label.is_some() {
                f.name.as_str()
            } else {
                ""
            };
            probe(
                &label_text(f.label.as_deref().unwrap_or(&f.name)),
                port,
                10.0,
            );
        }
        for w in &wired_rows {
            probe(&label_text(&w.name), "", 10.0);
        }
        if let Some(i) = insp.as_ref().filter(|_| one) {
            for (p, _) in &i.values {
                probe(p, "", 0.0);
            }
            for (o, _) in &i.outputs {
                probe(o, "", 14.0);
            }
        }
        let label_width = widest;
        let random = insp.as_ref().is_some_and(|i| i.random && one);
        let trail_width = fields
            .iter()
            .map(|f| {
                let range = f.suffix.clone().unwrap_or_else(|| f.range.clone());
                let shows = scrubbed(&f.kind) && !wired(f) && !slid(f) && !range.is_empty();
                let mut w: f32 = if shows {
                    measure(window, cx, &range, FontWeight::NORMAL, false)
                } else {
                    0.0
                };
                if random && f.name == "seed" && !wired(f) {
                    w = w.max(CONTROL_HEIGHT);
                }
                w
            })
            .fold(0.0, f32::max)
            .ceil();

        let mut body = div()
            .w_full()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child({
                let probes = Rc::clone(&self.probes);
                canvas(
                    move |b, _, _| {
                        probes.borrow_mut().insert("body".into(), b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            });

        let title = if one {
            insp.as_ref().map(|i| i.title.clone()).unwrap_or_default()
        } else if form.one_type {
            tr_count(cx, "node-effects-nodes-927e4992", count, &[&form.title])
        } else {
            tr_count(cx, "node-effects-nodes-c6df613e", count, &[])
        };
        let mut head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .when(!one, |d| d.flex_1())
                    .font_weight(FontWeight::SEMIBOLD)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(title)),
            );
        if let Some(i) = insp.as_ref().filter(|_| one) {
            let id = i.id.clone();
            let name_w = measure(
                window,
                cx,
                &self
                    .editing
                    .as_ref()
                    .filter(|e| e.target == Target::Name)
                    .map_or(id.clone(), |e| e.input.text.clone()),
                FontWeight::NORMAL,
                true,
            );
            head = head
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(i.category.clone())),
                )
                .child(
                    div()
                        .w(px((name_w + 12.0 + 8.0).clamp(72.0, 140.0)))
                        .flex_shrink_0()
                        .child(self.text_box(
                            "node-inspector-name".into(),
                            Target::Name,
                            id,
                            String::new(),
                            true,
                            !self.name_refusal.is_empty(),
                            editable,
                            &pal,
                            cx,
                        )),
                );
        }
        body = body.child(head);
        if one && !self.name_refusal.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .text_right()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.danger)
                    .child(SharedString::from(self.name_refusal.clone())),
            );
        }
        if !one {
            body = body.child(
                div()
                    .w_full()
                    .font_family(UiFont::mono_family(cx))
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(form.ids.join(", "))),
            );
        }
        if let Some(i) = insp.as_ref().filter(|_| one) {
            let source = if i.known {
                i.summary.clone()
            } else {
                tr_args(cx, "node-effects-is-not-a-node-this", &[&i.node_type])
            };
            body = body.child(
                div()
                    .w_full()
                    .child(code_spans(&source, pal.muted, pal.raised, cx)),
            );
        }
        if !fields.is_empty() {
            body = body.child(self.section(
                tr(cx, "node-effects-fields"),
                tr(cx, "node-effects-drag-a-value-to-change"),
                &pal,
                cx,
            ));
            for f in &fields {
                body = body.child(self.field_editor(
                    f,
                    insp.as_ref().filter(|_| one),
                    FieldColumns {
                        label_width,
                        trail_width,
                        list_type: &list_type,
                    },
                    &pal,
                    window,
                    cx,
                ));
            }
        }
        if !wired_rows.is_empty() {
            body = body.child(self.section(tr(cx, "node-effects-wired"), String::new(), &pal, cx));
            for w in &wired_rows {
                let row = FormFieldRow {
                    name: w.name.clone(),
                    label: None,
                    kind: "Port".into(),
                    value: None,
                    mixed: false,
                    choices: Vec::new(),
                    choice_items: Vec::new(),
                    minimum: None,
                    maximum: None,
                    range: String::new(),
                    unit: String::new(),
                    suffix: None,
                    mono: false,
                    code: false,
                    changed: false,
                    summary: String::new(),
                    note: None,
                    placeholder: None,
                    problem: None,
                    from: w.from.clone(),
                    from_node: w.from_node.clone(),
                    from_port: w.from_port.clone(),
                    port_type: w.port_type.clone(),
                    tag_rows: Vec::new(),
                    styles: Vec::new(),
                };
                body = body.child(self.field_editor(
                    &row,
                    insp.as_ref(),
                    FieldColumns {
                        label_width,
                        trail_width: 0.0,
                        list_type: "",
                    },
                    &pal,
                    window,
                    cx,
                ));
            }
        }
        if let Some(i) = insp.as_ref().filter(|_| one) {
            let c = self.effects.read(cx).controller();
            let detail = match (i.emitted_lines, i.emitted_ms) {
                (Some(lines), Some(ms)) => tr_count(
                    cx,
                    "node-effects-wrote-lines-in-on-the",
                    lines,
                    &[&milliseconds(cx, ms)],
                ),
                _ if !i.values.is_empty() => tr_args(
                    cx,
                    "node-effects-from-the-last-run-a",
                    &[&milliseconds(cx, c.preview_ms())],
                ),
                _ => String::new(),
            };
            body = body.child(self.section(
                tr_args(cx, "node-effects-on-line", &[&i.values_line.to_string()]),
                detail,
                &pal,
                cx,
            ));
            if i.values.is_empty() {
                let text = if c.problems().iter().any(|p| p.severity == "error") {
                    "node-effects-not-run-the-graph-has"
                } else if i.lua && !c.trusted() {
                    "node-effects-not-run-the-file-s"
                } else {
                    "node-effects-no-values-this-node-didn"
                };
                body = body.child(
                    div()
                        .w_full()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(tr(cx, text))),
                );
            }
            for (port, text) in &i.values {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(label_width))
                                .flex_shrink_0()
                                .type_role(TypeRole::SMALL, cx)
                                .text_color(pal.muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(port.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(UiFont::mono_family(cx))
                                .type_role(TypeRole::SMALL, cx)
                                .line_clamp(3)
                                .child(SharedString::from(text.clone())),
                        ),
                );
            }
            if !i.outputs.is_empty() {
                body = body.child(self.section(
                    tr(cx, "node-effects-outputs"),
                    String::new(),
                    &pal,
                    cx,
                ));
                let wires = c.wires();
                for (name, t) in &i.outputs {
                    let feeds: Vec<String> = wires
                        .iter()
                        .filter(|w| w.from_node == i.id && w.from_port == *name)
                        .map(|w| format!("{} › {}", w.to_node, w.to_port))
                        .collect();
                    let text = if feeds.is_empty() {
                        crate::add_popup_view::type_title(cx, t)
                    } else {
                        tr_args(cx, "node-effects-text-8288c105", &[&feeds.join(", ")])
                    };
                    body = body.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(label_width))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(port_marker(t, false, &pal))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .type_role(TypeRole::SMALL, cx)
                                            .text_color(pal.muted)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(name.clone())),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_role(TypeRole::SMALL, cx)
                                    .when(!feeds.is_empty(), |d| {
                                        d.font_family(UiFont::mono_family(cx))
                                    })
                                    .text_color(if feeds.is_empty() {
                                        pal.muted
                                    } else {
                                        pal.text
                                    })
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(text)),
                            ),
                    );
                }
            }
        }
        if count > 1 {
            body = body
                .child(self.section(tr(cx, "node-effects-selection"), String::new(), &pal, cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.0))
                        .child(
                            button(
                                "node-selection-group",
                                tr(cx, "node-effects-group"),
                                false,
                                true,
                                editable,
                                &pal,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.effects.update(cx, |e, cx| {
                                        e.with_document(cx, |c, s| c.group_selection(s));
                                    });
                                },
                            )),
                        )
                        .child(
                            button(
                                "node-selection-delete",
                                tr(cx, "node-effects-delete"),
                                false,
                                true,
                                editable,
                                &pal,
                            )
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.effects.update(cx, |e, cx| {
                                        e.edit(cx, |c, s| c.remove_selected(s));
                                    });
                                },
                            )),
                        ),
                );
            if form.one_type {
                body = body.child(
                    div()
                        .w_full()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(tr(
                            cx,
                            "node-effects-values-from-the-last-run",
                        ))),
                );
            }
        }
        if let Some(i) = insp.as_ref().filter(|i| one && !i.warnings.is_empty()) {
            body = body.child(self.section(
                tr(cx, "node-effects-problems-266ce18e"),
                String::new(),
                &pal,
                cx,
            ));
            for w in &i.warnings {
                let (role, colour) = match w.severity.as_str() {
                    "error" => ("notice-error", pal.danger),
                    "info" => ("notice-info", pal.accent),
                    _ => ("notice-warning", pal.warning),
                };
                let mut text = div().flex_1().min_w_0().flex().flex_col();
                if !w.port.is_empty() {
                    text = text.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(label_text(&w.port))),
                    );
                }
                text = text.child(
                    div()
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(pal.muted)
                        .child(SharedString::from(w.message.clone())),
                );
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(8.0))
                        .child(icon(role, 16.0, colour, colour, window, cx))
                        .child(text),
                );
            }
        }

        root = root.child(
            div()
                .id("node-inspector-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(body.relative()),
        );
        if let Some(m) = &self.menu {
            root = root.child(menu_popup(
                m,
                &pal,
                window,
                cx,
                |v: &mut Self| &mut v.menu,
                |this, id, window, cx| {
                    this.pick_menu(id, window, cx);
                },
            ));
        }
        let view = cx.entity().downgrade();
        root.child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let mv = view.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let _ = mv.update(cx, |this, cx| {
                            if this.drag.is_some() || this.slider.is_some() {
                                this.mouse_move(ev, cx);
                            }
                        });
                    });
                    let up = view.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let _ = up.update(cx, |this, cx| {
                            if this.drag.is_some() || this.slider.is_some() {
                                this.mouse_up(window, cx);
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_0(),
        )
        .into_any_element()
    }
}

fn unreachable_form() -> FormModel {
    FormModel {
        ids: Vec::new(),
        count: 0,
        one_type: false,
        node_type: String::new(),
        title: String::new(),
        fields: Vec::new(),
        wired: Vec::new(),
    }
}
