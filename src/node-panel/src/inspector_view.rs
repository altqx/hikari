use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Div, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollHandle, SharedString, Stateful, Subscription, Task, Window,
    accesskit, canvas, div, prelude::*, px,
};
use gpui_component::input::{Input, InputEvent};
use hikari_dock::{BasePanel, Panel, PanelEvent};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    CheckBox, CheckState, ChoiceDetail, ChoiceSearch, ComboBox, ControlColours, EditableComboBox,
    FieldLook, ScrollBar, Segment, SegmentedButtons, TextArea, TextField, ToolButton, ValueHandler,
    accessible_slider, control_scope, field_frame, rgba, scroll_area, tab_focused, with_tooltip,
    with_tooltip_content,
};
use hikari_shell::{
    ColourPickerOptions, ColourPopover, ColourPopoverEvent, EmptyStateView, FontFamilyBoxEvent,
    FontFamilyBoxView, I18nHandle, LocaleDirectionExt as _, SettingsHandle, TagColour,
    key_dispatch_context, panel_padding_px, program_direction, shell_window_of,
};
use hikari_subtitle::LineId;
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use serde_json::{Map, Value, json};

use crate::controller::{
    FieldControl, FormFieldRow, FormModel, FormTagRow, InspectorModel, WiredInputRow,
};
use crate::field_inputs::{
    CancelTyping, FieldInputs, FieldText, Scrub, StepDown, StepDownFine, StepUp, StepUpFine,
    VALUE_FIELD_CONTEXT, bind_value_field_keys, value_font,
};
use crate::field_values::point_slots;
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, field_title, tr, tr_args, tr_count};
use crate::texture_swatch::TextureSwatch;
use crate::widgets::{
    CONTROL_HEIGHT, Pal, RADIUS, alpha, button, code_spans, icon, icon_text_button, port_marker,
    tool_button,
};

pub const PANEL_NODE_INSPECTOR: &str = "NodeInspector";

#[derive(Clone, Copy)]
struct FieldColumns<'a> {
    label_width: f32,
    trail_width: f32,
    list_type: &'a str,
}

const SEGMENTED_CHOICES: usize = 4;
const SMALL_CONTROL: f32 = 22.0;
const DRAG_DISTANCE: f32 = 10.0;
const PIXELS_PER_STEP: f32 = 4.0;
const REPEAT_DELAY: Duration = Duration::from_millis(300);
const REPEAT_INTERVAL: Duration = Duration::from_millis(100);

/// Where a typed or scrubbed number goes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Slot {
    Whole,
    Index(usize),
}

/// What a text or number field edits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

struct ScrubDrag {
    target: Target,
    scrub: Scrub,
    shown: f64,
    press_x: Pixels,
    scrubbing: bool,
}

struct SliderDrag {
    field: String,
    min: f64,
    max: f64,
    alpha: bool,
}

/// The Node panel of Node effects mode: the selected nodes' fields and last-run values
/// (`NodeInspector.qml`, `NodeFieldEditor.qml`, `NodeTagListEditor.qml`).
pub struct NodeInspectorView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    fields: FieldInputs<Target>,
    fonts: HashMap<Target, FontBox>,
    place: GraphPlace,
    drag: Option<ScrubDrag>,
    slider: Option<SliderDrag>,
    held_stepper: Option<Task<()>>,
    stepper_repeated: bool,
    name_refusal: String,
    refusals: HashMap<String, String>,
    colours: Option<Entity<ColourPopover>>,
    colour_pick: Option<ColourPick>,
    probes: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    selection: Vec<String>,
    drawn: Vec<FormFieldRow>,
    card: Option<CardInput>,
    texture: TextureSwatch,
    _subscriptions: Vec<Subscription>,
}

/// The input that a view on a node's card edits, in place of the selected nodes' fields.
struct CardInput {
    node: String,
    field: FormFieldRow,
    zoom: f32,
    width: f32,
}

struct FontBox {
    view: Entity<FontFamilyBoxView>,
    drawn: bool,
    _events: Subscription,
}

/// What the colour popover is open for, and the value Cancel puts back.
struct ColourPick {
    target: Target,
    before: ColourBefore,
}

enum ColourBefore {
    Fields(String, Vec<(String, Option<Value>)>),
    Shown(Value),
}

/// The document, graph and group whose nodes are selected.
type GraphPlace = (Option<EntityId>, Option<LineId>, Vec<String>);

impl EventEmitter<PanelEvent> for NodeInspectorView {}

fn row_title(f: &FormFieldRow, cx: &App) -> String {
    f.label
        .as_deref()
        .map_or_else(|| field_title(cx, &f.name), label_text)
}

fn label_text(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut c = spaced.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn choice_label(f: &FormFieldRow, index: usize) -> SharedString {
    f.choice_items
        .get(index)
        .map(|item| item.label.clone())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| label_text(&f.choices[index]))
        .into()
}

fn choice_details(f: &FormFieldRow) -> Vec<ChoiceDetail> {
    f.choices
        .iter()
        .enumerate()
        .map(|(index, id)| ChoiceDetail {
            id: id.clone().into(),
            group: f
                .choice_items
                .get(index)
                .and_then(|item| item.group.clone())
                .map(SharedString::from),
        })
        .collect()
}

fn choice_search(cx: &App) -> ChoiceSearch {
    ChoiceSearch {
        placeholder: tr(cx, "nodes-choice-search-placeholder").into(),
        no_matches: tr(cx, "nodes-choice-no-matches").into(),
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

fn typed_number(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|n: &f64| n.is_finite())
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

fn hex_colour(s: &str) -> Option<u32> {
    is_hex_colour(s)
        .then(|| u32::from_str_radix(&s[1..], 16).ok())
        .flatten()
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
    f.kind == "Alpha"
        || f.control == FieldControl::Slider
        || (f.minimum == Some(0.0) && f.maximum == Some(1.0))
}

fn wired(f: &FormFieldRow) -> bool {
    !f.from.is_empty()
}

impl NodeInspectorView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind_value_field_keys(cx);
        let effects = NodeEffects::of(window, cx);
        let shell = shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        let settings = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
        let colours = i18n.zip(settings).map(|(i18n, settings)| {
            cx.new(|cx| ColourPopover::installed(i18n, settings, shell, cx))
        });
        let graph = cx.subscribe(&effects, |this, _, event: &NodeEffectsEvent, cx| {
            if *event == NodeEffectsEvent::Changed {
                this.graph_changed(cx);
            }
        });
        let picks = colours
            .as_ref()
            .map(|colours| cx.subscribe_in(colours, window, Self::colour_event));
        let mut this = Self {
            effects,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            fields: FieldInputs::default(),
            fonts: HashMap::new(),
            place: GraphPlace::default(),
            drag: None,
            slider: None,
            held_stepper: None,
            stepper_repeated: false,
            name_refusal: String::new(),
            refusals: HashMap::new(),
            colours,
            colour_pick: None,
            probes: Rc::new(RefCell::new(HashMap::new())),
            selection: Vec::new(),
            drawn: Vec::new(),
            card: None,
            texture: TextureSwatch::default(),
            _subscriptions: std::iter::once(graph).chain(picks).collect(),
        };
        (this.place, this.selection) = this.selected(cx);
        this
    }

    /// The editor of `field` on `node`'s card, as qt-final's `NodeFieldEditor.onCard`.
    pub(crate) fn on_card(
        node: String,
        field: FormFieldRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::new(window, cx);
        this.colours = None;
        this.card = Some(CardInput {
            node,
            field,
            zoom: 1.0,
            width: 0.0,
        });
        this
    }

    pub(crate) fn set_card(&mut self, field: FormFieldRow, zoom: f32, width: f32) {
        if let Some(card) = &mut self.card {
            card.field = field;
            card.zoom = zoom;
            card.width = width;
        }
    }

    /// Why the value typed on the card was refused.
    pub(crate) fn card_refusal(&self) -> Option<&str> {
        let card = self.card.as_ref()?;
        let refusal = self.refusals.get(&card.field.name)?;
        (!refusal.is_empty()).then_some(refusal)
    }

    fn zoom(&self) -> f32 {
        self.card.as_ref().map_or(1.0, |card| card.zoom)
    }

    fn scaled(&self, length: f32) -> Pixels {
        px(length * self.zoom())
    }

    fn control_height(&self) -> f32 {
        if self.card.is_some() {
            SMALL_CONTROL * self.zoom()
        } else {
            CONTROL_HEIGHT
        }
    }

    fn value_font(&self, mono: bool, cx: &App) -> (SharedString, f32) {
        let (family, size) = value_font(mono, cx);
        (family, size * self.zoom())
    }

    fn selected(&self, cx: &App) -> (GraphPlace, Vec<String>) {
        let effects = self.effects.read(cx);
        let c = effects.controller();
        let document = effects.session_entity().map(Entity::entity_id);
        (
            (document, c.current(), c.path().to_vec()),
            c.selection().to_vec(),
        )
    }

    fn graph_changed(&mut self, cx: &mut Context<Self>) {
        if self.card.is_some() {
            cx.notify();
            return;
        }
        let (place, selection) = self.selected(cx);
        let same_place = self.place == place;
        self.place = place;
        if !same_place || selection != self.selection {
            let before = std::mem::replace(&mut self.selection, selection);
            if same_place {
                self.finish_typing_for(before, cx);
            } else {
                self.colour_pick = None;
            }
            self.effects
                .update(cx, |e, cx| e.controller_mut(cx).cancel_pick());
            self.name_refusal.clear();
            self.refusals.clear();
            self.fields.restart();
            self.fonts.clear();
        }
        cx.notify();
    }

    /// Writes what was typed for the nodes in `before`, which another selection has replaced.
    fn finish_typing_for(&mut self, before: Vec<String>, cx: &mut Context<Self>) {
        let retyped = self.fields.retyped();
        let fonts = self.typed_fonts(cx);
        if retyped.is_empty() && fonts.is_empty() {
            return;
        }
        let effects = self.effects.clone();
        let select = |nodes: Vec<String>, cx: &mut Context<Self>| {
            effects.update(cx, |e, cx| e.controller_mut(cx).set_selection(nodes));
        };
        select(before.clone(), cx);
        for target in &retyped {
            self.finish_edit(target, cx);
        }
        for (target, family) in fonts {
            self.write_font(&target, family, cx);
        }
        let after = self.effects.read(cx).controller().selection().to_vec();
        for (from, to) in before.iter().zip(after) {
            for node in self.selection.iter_mut().filter(|node| *node == from) {
                node.clone_from(&to);
            }
        }
        select(self.selection.clone(), cx);
    }

    fn finish_typing(&mut self, cx: &mut Context<Self>) {
        for target in self.fields.retyped() {
            self.finish_edit(&target, cx);
        }
        for (target, family) in self.typed_fonts(cx) {
            self.write_font(&target, family, cx);
        }
    }

    fn typed_fonts(&mut self, cx: &mut Context<Self>) -> Vec<(Target, String)> {
        self.fonts
            .iter()
            .filter_map(|(target, font)| {
                let family = font.view.update(cx, |view, _| view.take_typed())?;
                Some((target.clone(), family))
            })
            .collect()
    }

    fn write_font(&mut self, target: &Target, family: String, cx: &mut Context<Self>) {
        match target {
            Target::Font(field) => {
                let current = self.field(field, cx).map(|f| text_of(f.value.as_ref()));
                if current.as_deref() == Some(&family)
                    || !self.apply(field, Value::String(family), cx)
                {
                    return;
                }
            }
            Target::TagText { field, row, .. } => {
                let current = self.tag_row_value(field, *row, cx);
                if current.is_none_or(|row| text_of(Some(&row.value)) == family) {
                    return;
                }
                self.set_tag_value(field, *row, Value::String(family), cx);
            }
            _ => return,
        }
        self.commit(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn font_box(
        &mut self,
        target: Target,
        text: &str,
        placeholder: &str,
        label: String,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (family, size) = self.value_font(false, cx);
        let height = self.control_height();
        let state = self.spoken_state_of(&target, cx);
        let font = self.fonts.entry(target.clone()).or_insert_with(|| {
            let mut families = cx.text_system().all_font_names();
            families.retain(|family| !family.starts_with('.'));
            families.sort_by_key(|family| family.to_lowercase());
            families.dedup();
            let view = cx.new(|cx| {
                FontFamilyBoxView::new(families, window, cx)
                    .fill()
                    .with_label(label)
            });
            let events = cx.subscribe(&view, move |this, _, event: &FontFamilyBoxEvent, cx| {
                let (FontFamilyBoxEvent::Picked(family)
                | FontFamilyBoxEvent::EditingFinished(family)) = event;
                this.write_font(&target, family.clone(), cx);
            });
            FontBox {
                view,
                drawn: true,
                _events: events,
            }
        });
        font.drawn = true;
        font.view.update(cx, |view, cx| {
            view.set_font(family, size);
            view.set_height(height);
            view.set_disabled(!enabled);
            view.set_description(state);
            view.set_placeholder(placeholder, window, cx);
            view.set_text(text, window, cx);
        });
        font.view.clone().into_any_element()
    }

    pub(crate) fn typing(&self, window: &Window, cx: &App) -> bool {
        self.fields.typing(window, cx)
            || self
                .fonts
                .values()
                .any(|font| font.view.focus_handle(cx).is_focused(window))
    }

    fn drop_undrawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.drop_undrawn(&self.focus, window, cx);
        self.fonts.retain(|_, font| std::mem::take(&mut font.drawn));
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
        if let Some(card) = &self.card {
            let effects = self.effects.read(cx);
            return effects
                .controller()
                .card_field(&card.node, name, effects.document(cx)?);
        }
        self.models(cx)
            .1?
            .fields
            .into_iter()
            .find(|f| f.name == name)
    }

    fn apply(&mut self, name: &str, value: Value, cx: &mut Context<Self>) -> bool {
        let node = self.card.as_ref().map(|card| card.node.clone());
        let c = self.effects.read(cx).controller();
        let refusal = match &node {
            Some(node) => c.node_field_refusal(node, name, &value),
            None => c.field_refusal(name, &value),
        }
        .unwrap_or_default();
        let ok = refusal.is_empty();
        self.refusals.insert(name.to_owned(), refusal);
        if ok {
            self.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| match &node {
                    Some(node) => c.set_field(node, name, &value, s),
                    None => {
                        c.set_selected_field(name, &value, s);
                    }
                });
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
        let node = self.card.as_ref().map(|card| card.node.clone());
        self.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, s| match &node {
                Some(node) => c.reset_field(node, name, s),
                None => c.reset_selected_field(name, s),
            });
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

    fn with_slot(f: &FormFieldRow, slot: usize, v: Value) -> Value {
        let mut out: Vec<Value> = if f.kind == "Fade7" {
            let fade = fade7_values(f.value.as_ref());
            fade.into_iter().map(number_value).collect()
        } else {
            point_slots(f.value.as_ref().unwrap_or(&Value::Null)).to_vec()
        };
        if let Some(slot) = out.get_mut(slot) {
            *slot = v;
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
                    (Slot::Index(i), "Fade7") => Self::with_slot(&f, *i, number_value(v.round())),
                    (Slot::Index(i), _) => Self::with_slot(&f, *i, number_value(v)),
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

    fn step_by(&mut self, target: &Target, count: f64, fine: bool, cx: &mut Context<Self>) {
        if let Some(next) = self.fields.step(target, count, fine) {
            self.scrub_edited(target, next, cx);
        }
    }

    fn hold_stepper(&mut self, target: Target, count: f64, cx: &mut Context<Self>) {
        self.stepper_repeated = false;
        self.held_stepper = Some(cx.spawn(async move |this, cx| {
            let mut wait = REPEAT_DELAY;
            loop {
                cx.background_executor().timer(wait).await;
                wait = REPEAT_INTERVAL;
                let stepped = this.update(cx, |this, cx| {
                    this.stepper_repeated = true;
                    this.step_by(&target, count, false, cx);
                });
                if stepped.is_err() {
                    break;
                }
            }
        }));
    }

    fn field_event(
        &mut self,
        target: &Target,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let number = matches!(target, Target::Scrub { .. } | Target::TagScrub { .. });
        match event {
            InputEvent::Change => {
                self.fields.mark_retyped(target);
                if let Some(text) = self.fields.text(target, cx) {
                    self.typed(target, text, cx);
                }
            }
            InputEvent::PressEnter { .. } if !matches!(target, Target::Code(_)) => {
                self.finish_edit(target, cx);
            }
            InputEvent::PressEnter { .. } => {}
            InputEvent::Focus if number => {
                self.fields.start_typing_value(target, window, cx);
            }
            InputEvent::Focus => {}
            InputEvent::Blur => {
                self.finish_edit(target, cx);
                if number {
                    self.fields.show_value(target, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn cancel_typing(&mut self, target: &Target, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.fields.show_value(target, window, cx);
        let refused = match target {
            Target::Scrub { field, .. } => self.refusals.remove(field),
            _ => None,
        }
        .is_some_and(|refusal| !refusal.is_empty());
        if typed || refused {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// Ends the typing in a field: text that waited for this is written now.
    fn finish_edit(&mut self, target: &Target, cx: &mut Context<Self>) {
        if let Some(text) = self.fields.take_retyped(target, cx) {
            match target {
                Target::Name => self.finish_name(&text, cx),
                Target::Colour(field) | Target::Font(field) | Target::Style(field) => {
                    let current = self
                        .field(field, cx)
                        .map(|f| text_of(f.value.as_ref()))
                        .unwrap_or_default();
                    if text != current {
                        self.apply(field, Value::String(text), cx);
                    }
                }
                Target::TagColour { field, row } => {
                    if is_hex_colour(&text) {
                        self.set_tag_value(field, *row, Value::String(text), cx);
                    }
                }
                Target::TagText {
                    field,
                    row,
                    live: false,
                } => self.set_tag_value(field, *row, Value::String(text), cx),
                Target::Scrub {
                    field,
                    slot,
                    typed: true,
                } => match slot {
                    Slot::Whole => self.apply_typed(field, &text, cx),
                    Slot::Index(i) => {
                        let v =
                            typed_number(&text).map_or_else(|| Value::String(text), number_value);
                        if let Some(f) = self.field(field, cx) {
                            let value = Self::with_slot(&f, *i, v);
                            self.apply(field, value, cx);
                        }
                    }
                },
                Target::Scrub { typed: false, .. } | Target::TagScrub { .. } => {
                    if let Some(n) = typed_number(&text) {
                        self.scrub_edited(target, n, cx);
                    }
                }
                Target::Text { .. }
                | Target::Code(_)
                | Target::ListItem { .. }
                | Target::TagText { live: true, .. }
                | Target::TagDrawing { .. } => {}
            }
        }
        self.commit(cx);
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
            for node in self.selection.iter_mut().filter(|node| **node == id) {
                node.clone_from(&to);
            }
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let typing = self.typing(window, cx)
            || key_dispatch_context(&window.context_stack(), cx).in_text_field;
        if dispatch_global_key(ks, typing, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Text that goes to the graph with each keystroke.
    fn typed(&mut self, target: &Target, text: String, cx: &mut Context<Self>) {
        match target {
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
                    let v = match typed_number(&text) {
                        Some(n) if *number => number_value(n),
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
            } => self.set_tag_value(field, *row, Value::String(text), cx),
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

    fn pick_choice(&mut self, field: &str, index: usize, cx: &mut Context<Self>) {
        let choice = self
            .field(field, cx)
            .and_then(|f| f.choices.get(index).cloned());
        if let Some(choice) = choice {
            self.apply(field, Value::String(choice), cx);
        }
    }

    fn pick_tag(&mut self, field: &str, row: usize, index: usize, cx: &mut Context<Self>) {
        let tag = self
            .field(field, cx)
            .and_then(|f| f.choices.get(index).cloned());
        if let Some(tag) = tag {
            self.set_tag(field, row, &tag, cx);
        }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let pixels_per_step = PIXELS_PER_STEP * self.zoom();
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
            let steps = (f32::from(dx) / pixels_per_step).round() as f64;
            let fine = ev.modifiers.shift;
            let next = s.stepped(steps, fine).unwrap_or(s.value);
            if next == d.shown {
                return;
            }
            d.shown = next;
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
            let t = if program_direction(cx).is_rtl() {
                1.0 - t
            } else {
                t
            };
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
                self.fields.focus(&d.target, window, cx);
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
            .flex_row_for(pal.dir)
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
                    .text_align_for(pal.dir.flipped())
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(detail)),
            )
            .into_any_element()
    }
    /// What a screen reader says about `field` after its value.
    fn spoken_state(&self, field: &FormFieldRow, cx: &App) -> String {
        let changed = field
            .changed
            .then(|| tr(cx, "node-effects-changed-from-the-default"));
        let refusal = self
            .refusals
            .get(&field.name)
            .filter(|refusal| !refusal.is_empty())
            .or(field.problem.as_ref())
            .cloned();
        [changed, refusal]
            .into_iter()
            .flatten()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn spoken_state_of(&self, target: &Target, cx: &App) -> String {
        let (Target::Text { field, .. }
        | Target::Colour(field)
        | Target::Font(field)
        | Target::Style(field)
        | Target::Code(field)
        | Target::Scrub { field, .. }) = target
        else {
            return String::new();
        };
        self.drawn
            .iter()
            .find(|row| row.name == *field)
            .map_or_else(String::new, |row| self.spoken_state(row, cx))
    }

    /// What a screen reader calls the field for `target`.
    fn spoken(&self, target: &Target, cx: &App) -> String {
        let field = |name: &String| self.drawn.iter().find(|f| f.name == *name);
        let title =
            |name: &String| field(name).map_or_else(|| field_title(cx, name), |f| row_title(f, cx));
        let tag = |name: &String, row: usize| field(name).and_then(|f| f.tag_rows.get(row));
        let numbered = |id: &str, n: usize| tr_args(cx, id, &[&n.to_string()]);
        let part = |kind: &str, slot: usize| match (kind, slot) {
            ("Fade7", 0..3) => numbered("node-effects-alpha-103424a1", slot + 1),
            ("Fade7", _) => numbered("node-effects-time-a3f45c76", slot - 2),
            ("Clip", 0) => tr(cx, "node-effects-left"),
            ("Clip", 1) => tr(cx, "node-effects-top"),
            ("Clip", 2) => tr(cx, "node-effects-right"),
            ("Clip", _) => tr(cx, "node-effects-bottom"),
            (_, 0) => tr(cx, "node-effects-x-position"),
            _ => tr(cx, "node-effects-y-position"),
        };
        match target {
            Target::Name => tr(cx, "node-effects-name"),
            Target::Code(name) if name == "code" => tr(cx, "node-effects-lua-code"),
            Target::Text { field: name, .. }
            | Target::Colour(name)
            | Target::Font(name)
            | Target::Style(name)
            | Target::Code(name)
            | Target::Scrub {
                field: name,
                slot: Slot::Whole,
                ..
            } => title(name),
            Target::Scrub {
                field: name,
                slot: Slot::Index(slot),
                ..
            } => part(field(name).map_or("", |f| f.kind.as_str()), *slot),
            Target::ListItem { index, .. } => numbered("node-effects-value-77936790", index + 1),
            Target::TagScrub {
                field: name,
                row,
                slot: Slot::Index(slot),
            } => part(tag(name, *row).map_or("", |r| r.meta.kind.as_str()), *slot),
            Target::TagScrub {
                field: name, row, ..
            }
            | Target::TagText {
                field: name, row, ..
            }
            | Target::TagColour { field: name, row } => {
                tag(name, *row).map_or_else(String::new, |r| r.meta.tag.clone())
            }
            Target::TagDrawing { .. } => tr(cx, "node-effects-drawing-commands"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_box(
        &mut self,
        id: String,
        target: Target,
        text: String,
        placeholder: String,
        mono: bool,
        refused: bool,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TextField {
        let state = self.fields.line(
            &target,
            FieldText {
                text,
                placeholder,
                scrub: None,
            },
            Self::field_event,
            window,
            cx,
        );
        let (family, size) = self.value_font(mono, cx);
        TextField::new(SharedString::from(id), &state)
            .font(family, size)
            .height(self.control_height())
            .aria_label(self.spoken(&target, cx))
            .aria_description(self.spoken_state_of(&target, cx))
            .error(refused)
            .disabled(!enabled)
    }

    #[allow(clippy::too_many_arguments)]
    fn style_box(
        &mut self,
        id: String,
        target: Target,
        text: String,
        placeholder: String,
        styles: &[String],
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text = FieldText {
            text,
            placeholder,
            scrub: None,
        };
        let state = self
            .fields
            .line(&target, text, Self::field_event, window, cx);
        let items = styles.iter().map(SharedString::from).collect();
        let (family, size) = self.value_font(false, cx);
        let view = cx.weak_entity();
        EditableComboBox::new(SharedString::from(id), &state, items)
            .aria_label(self.spoken(&target, cx))
            .aria_description(self.spoken_state_of(&target, cx))
            .font(family, size)
            .height(self.control_height())
            .disabled(!enabled)
            .on_select(move |_, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.fields.mark_retyped(&target);
                    this.finish_edit(&target, cx);
                });
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn scrub_field(
        &mut self,
        id: String,
        target: Target,
        scrub: Scrub,
        placeholder: String,
        unit: String,
        refused: bool,
        enabled: bool,
        pal: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.fields.line(
            &target,
            FieldText {
                text: String::new(),
                placeholder,
                scrub: Some(scrub),
            },
            Self::field_event,
            window,
            cx,
        );
        let c = ControlColours::active(cx);
        let focus = state.read(cx).focus_handle(cx);
        let editing = enabled && focus.is_focused(window);
        let look = FieldLook {
            disabled: !enabled,
            editing,
            keyboard_focus: editing && tab_focused(&focus, window, cx),
            error: refused,
            hover_fill: None,
        };
        let (family, size) = self.value_font(false, cx);
        let step_width = self.scaled(16.0);
        let spoken = SharedString::from(self.spoken(&target, cx));
        let spoken_state = SharedString::from(self.spoken_state_of(&target, cx));
        let stepper = |dir: f64, target: Target, cx: &mut Context<Self>| {
            let hover = pal.hover;
            div()
                .id(SharedString::from(format!(
                    "{id}-{}",
                    if dir < 0.0 { "down" } else { "up" }
                )))
                .role(accesskit::Role::Button)
                .aria_label(tr(
                    cx,
                    if dir < 0.0 {
                        "node-effects-step-down"
                    } else {
                        "node-effects-step-up"
                    },
                ))
                .w(step_width)
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS))
                .text_size(px(size))
                .text_color(if enabled { pal.muted } else { pal.disabled })
                .when(enabled, move |d| {
                    d.hover(move |s| s.bg(hover)).cursor_pointer()
                })
                .child(if dir < 0.0 {
                    pal.dir.chevron_back()
                } else {
                    pal.dir.chevron_forward()
                })
                .when(enabled, |d| {
                    let held = target.clone();
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.hold_stepper(held.clone(), dir, cx);
                        }),
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            if !std::mem::take(&mut this.stepper_repeated) {
                                this.step_by(&target, dir, false, cx);
                            }
                        },
                    ))
                })
        };
        let ink = if enabled { c.text } else { c.muted };
        let drag = target.clone();
        let cancel = target.clone();
        let steps = || {
            let target = target.clone();
            move |this: &mut Self, count: f64, fine: bool, cx: &mut Context<Self>| {
                this.step_by(&target, count, fine, cx);
            }
        };
        let (up, up_fine, down, down_fine) = (steps(), steps(), steps(), steps());
        let middle = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .key_context(VALUE_FIELD_CONTEXT)
            .on_action(cx.listener(move |this, _: &StepUp, _, cx| up(this, 1.0, false, cx)))
            .on_action(cx.listener(move |this, _: &StepUpFine, _, cx| up_fine(this, 1.0, true, cx)))
            .on_action(cx.listener(move |this, _: &StepDown, _, cx| down(this, -1.0, false, cx)))
            .on_action(
                cx.listener(move |this, _: &StepDownFine, _, cx| down_fine(this, -1.0, true, cx)),
            )
            .on_action(cx.listener(move |this, _: &CancelTyping, window, cx| {
                this.cancel_typing(&cancel, window, cx);
            }))
            .child(
                Input::new(&state)
                    .aria_label(spoken.clone())
                    .when(!spoken_state.is_empty(), |input| {
                        input.aria_description(spoken_state.clone())
                    })
                    .appearance(false)
                    .disabled(!enabled)
                    .px(px(0.0))
                    .py(px(0.0))
                    .h_full()
                    .text_center()
                    .font_family(family)
                    .text_size(px(size))
                    .text_color(rgba(ink)),
            )
            .when(enabled && !editing, |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .occlude()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag = Some(ScrubDrag {
                                    target: drag.clone(),
                                    scrub,
                                    shown: scrub.value,
                                    press_x: ev.position.x,
                                    scrubbing: false,
                                });
                            }),
                        ),
                )
            });
        let view = cx.weak_entity();
        let spin = target.clone();
        field_frame(look, &c)
            .flex_row_for(pal.dir)
            .id(SharedString::from(id.clone()))
            .role(accesskit::Role::SpinButton)
            .aria_label(spoken)
            .when(!spoken_state.is_empty(), |d| {
                d.aria_description(spoken_state)
            })
            .when(!scrub.blank, |d| d.aria_numeric_value(scrub.value))
            .when_some(scrub.min, |d, min| d.aria_min_numeric_value(min))
            .when_some(scrub.max, |d, max| d.aria_max_numeric_value(max))
            .aria_numeric_value_step(scrub.step)
            .when(enabled, |d| {
                [
                    (accesskit::Action::Increment, 1.0),
                    (accesskit::Action::Decrement, -1.0),
                ]
                .into_iter()
                .fold(d, |d, (action, count)| {
                    let (view, spin) = (view.clone(), spin.clone());
                    d.on_a11y_action(action, move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.step_by(&spin, count, false, cx);
                            this.commit(cx);
                        });
                    })
                })
            })
            .w_full()
            .h(px(self.control_height()))
            .min_w(self.scaled(60.0))
            .when(self.card.is_some() && refused, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(px(-1.0))
                        .rounded(px(RADIUS))
                        .border_2()
                        .border_color(pal.danger),
                )
            })
            .child(stepper(-1.0, target.clone(), cx))
            .child(middle)
            .when(!unit.is_empty(), |d| {
                d.child(
                    div()
                        .ms_for(pal.dir.flipped(), self.scaled(2.0))
                        .text_size(px(size))
                        .text_color(pal.muted)
                        .child(SharedString::from(unit.clone())),
                )
            })
            .child(stepper(1.0, target, cx))
            .into_any_element()
    }

    fn colour_event(
        &mut self,
        _: &Entity<ColourPopover>,
        event: &ColourPopoverEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ColourPopoverEvent::Preview(colour) => self.colour_picked(*colour, cx),
            ColourPopoverEvent::Accept(_) => {
                self.colour_pick = None;
                window.focus(&self.focus, cx);
            }
            ColourPopoverEvent::Cancel => {
                if let Some(ColourPick { target, before }) = self.colour_pick.take() {
                    match before {
                        ColourBefore::Fields(field, values) => {
                            self.refusals.remove(&field);
                            self.effects.update(cx, |e, cx| {
                                e.with_document(cx, |c, s| {
                                    c.restore_field_values(&field, &values, s);
                                });
                            });
                        }
                        ColourBefore::Shown(value) => self.set_colour(&target, value, cx),
                    }
                }
                window.focus(&self.focus, cx);
            }
            ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => {}
        }
    }

    fn colour_picked(&mut self, colour: TagColour, cx: &mut Context<Self>) {
        if let Some(pick) = &self.colour_pick {
            let target = pick.target.clone();
            let hex = format!("#{:02X}{:02X}{:02X}", colour.r, colour.g, colour.b);
            self.set_colour(&target, Value::String(hex), cx);
        }
    }

    fn set_colour(&mut self, target: &Target, value: Value, cx: &mut Context<Self>) {
        match target {
            Target::Colour(field) => {
                self.apply(field, value, cx);
            }
            Target::ListItem { .. } => self.typed(target, text_of(Some(&value)), cx),
            Target::TagColour { field, row } => {
                self.set_tag_value(field, *row, value, cx);
                self.commit(cx);
            }
            _ => {}
        }
    }

    fn choose_colour(
        &mut self,
        target: Target,
        shown: &str,
        anchor: Option<Bounds<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(colours) = self.colours.clone() else {
            return;
        };
        if let Some(colour) = colours.update(cx, |picker, cx| picker.accept_for_reopen(cx)) {
            self.colour_picked(colour, cx);
        }
        self.finish_typing(cx);
        let before = if let Target::Colour(field) = &target {
            let values = self
                .effects
                .read(cx)
                .controller()
                .selected_field_values(field);
            ColourBefore::Fields(field.clone(), values)
        } else {
            ColourBefore::Shown(Value::String(shown.to_owned()))
        };
        self.colour_pick = Some(ColourPick { target, before });
        let options = ColourPickerOptions {
            title: tr(cx, "node-effects-choose-a-colour").into(),
            has_alpha: false,
            anchor,
            ..ColourPickerOptions::default()
        };
        let [_, r, g, b] = hex_colour(shown).unwrap_or_default().to_be_bytes();
        colours.update(cx, |picker, cx| {
            picker.open_with(TagColour::rgb(r, g, b), options, cx);
        });
        cx.notify();
    }

    fn swatch(
        &self,
        target: Target,
        value: String,
        enabled: bool,
        pal: &Pal,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bounds = Rc::new(Cell::new(None));
        let probe = Rc::clone(&bounds);
        let colour = hex_colour(&value).map(gpui::rgb);
        div()
            .id(SharedString::from(format!("{target:?}")))
            .role(accesskit::Role::Button)
            .aria_label(tr(cx, "node-effects-choose-a-colour"))
            .relative()
            .size(px(self.control_height()))
            .flex_shrink_0()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(pal.line)
            .when_some(colour, |d, c| d.bg(c))
            .child(
                canvas(move |b, _, _| probe.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .when(enabled && self.colours.is_some(), |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.choose_colour(target.clone(), &value, bounds.get(), cx);
                }))
            })
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn field_editor(
        &mut self,
        f: &FormFieldRow,
        insp: Option<&InspectorModel>,
        columns: FieldColumns<'_>,
        pal: &Pal,
        window: &mut Window,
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
        let title = row_title(f, cx);
        let is_wired = wired(f);
        let port = f.kind == "Port";
        let random = insp.is_some_and(|i| i.random);
        let shows_new_seed = random && name == "seed" && !is_wired;
        let segmented = f.kind == "Choice"
            && f.control != FieldControl::ComboBox
            && f.choices.len() <= SEGMENTED_CHOICES
            && !is_wired
            && !port;
        let top_aligned = f.code || f.kind == "List" || f.kind == "Fade7";

        let editor: AnyElement = if is_wired || port {
            let mut row = div()
                .w_full()
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(4.0));
            if is_wired {
                row = row.child(
                    div()
                        .h(px(SMALL_CONTROL))
                        .px(px(8.0))
                        .min_w_0()
                        .flex()
                        .flex_row_for(pal.dir)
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
                                .mono_role(TypeRole::SMALL, cx)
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
                            format!("goto-{name}"),
                            "go-to-selection",
                            tr_args(cx, "node-effects-go-to", &[&from]),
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
                            format!("disc-{name}"),
                            "node-disconnect",
                            tr(cx, "node-effects-disconnect"),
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
            let text = text_of(f.value.as_ref());
            let (family, size) = value_font(true, cx);
            let line_height = f32::from(UiFont::current(cx).mono_text_line_height(px(size), cx));
            let lines = text.split('\n').count() as f32;
            let natural = lines * line_height + 12.0;
            let height = if name == "path_expression" {
                natural.clamp(line_height * 3.0 + 12.0, 120.0)
            } else {
                natural.max(120.0)
            };
            let id = SharedString::from(name.clone());
            let state = self.fields.code(
                &target,
                FieldText {
                    text,
                    placeholder: f.placeholder.clone().unwrap_or_default(),
                    scrub: None,
                },
                Self::field_event,
                window,
                cx,
            );
            TextArea::new(id, &state)
                .aria_label(self.spoken(&target, cx))
                .aria_description(self.spoken_state(f, cx))
                .font(family, size)
                .line_height(px(line_height))
                .height(height)
                .disabled(!editable)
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
                let mut row = div()
                    .w_full()
                    .flex()
                    .flex_row_for(pal.dir)
                    .items_center()
                    .gap(px(4.0));
                if list_type == "colour" {
                    let target = Target::ListItem {
                        field: name.clone(),
                        index: i,
                        number: false,
                    };
                    row = row.child(self.swatch(target, text.clone(), editable, pal, cx));
                }
                let remove = name.clone();
                row = row
                    .child(div().flex_1().min_w_0().child(self.text_box(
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
                        window,
                        cx,
                    )))
                    .child(
                        tool_button(
                            format!("list-remove-{name}-{i}"),
                            "remove",
                            tr_args(cx, "node-effects-remove-value", &[&(i + 1).to_string()]),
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
                    icon_text_button(
                        format!("list-add-{name}"),
                        "add",
                        tr(cx, "node-effects-add-value"),
                        editable,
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
            let cell = |i: usize,
                        unit: String,
                        scrub: Scrub,
                        this: &mut Self,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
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
                    window,
                    cx,
                )
            };
            let mut col = div().w_full().flex().flex_col().gap(px(4.0));
            let mut alphas = div().w_full().flex().flex_row_for(pal.dir).gap(px(4.0));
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
                alphas = alphas.child(div().flex_1().child(cell(
                    i,
                    format!("a{}", i + 1),
                    s,
                    self,
                    window,
                    cx,
                )));
            }
            col = col.child(alphas);
            for r in 0..2 {
                let mut row = div().w_full().flex().flex_row_for(pal.dir).gap(px(4.0));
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
                        window,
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
            let spoken_state = self.spoken_state(f, cx);
            let field = name.clone();
            let height = self.control_height();
            let knob = 16.0 * self.zoom();
            let view = cx.weak_entity();
            let spoken_field = name.clone();
            let speak: ValueHandler = Rc::new(move |value, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.apply(&spoken_field, number_value(value), cx);
                    this.commit(cx);
                });
            });
            let slider_step = if alpha_kind { 1.0 } else { 0.01 };
            let slider = div()
                .id(SharedString::from(key.clone()))
                .aria_label(title.clone())
                .when(!spoken_state.is_empty(), |d| {
                    d.aria_description(spoken_state)
                })
                .map(|d| {
                    let speak = editable.then_some(speak);
                    accessible_slider(d, value, (min, max), slider_step, speak)
                })
                .relative()
                .flex_1()
                .h(px(height))
                .flex()
                .items_center()
                .child(self.probe(key.clone()))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(self.scaled(4.0))
                        .rounded(self.scaled(2.0))
                        .bg(pal.control)
                        .child(
                            div()
                                .absolute()
                                .end_for(pal.dir.flipped(), px(0.0))
                                .top_0()
                                .h_full()
                                .w(gpui::relative(t))
                                .rounded(self.scaled(2.0))
                                .bg(if editable { pal.accent } else { pal.disabled }),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top(px((height - knob) / 2.0))
                        .left(gpui::relative(if pal.dir.is_rtl() { 1.0 - t } else { t }))
                        .ml(px(-knob / 2.0))
                        .size(px(knob))
                        .rounded_full()
                        .bg(pal.raised)
                        .border_1()
                        .border_color(pal.control),
                )
                .when(editable, |d| {
                    d.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.finish_typing(cx);
                            window.focus(&this.focus, cx);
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
                step: slider_step,
                fine: if alpha_kind { 1.0 } else { 0.001 },
                decimals: if alpha_kind { 0 } else { 3 },
            };
            div()
                .w_full()
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(self.scaled(8.0))
                .child(slider)
                .child(
                    div()
                        .w(self.scaled(72.0))
                        .flex_shrink_0()
                        .child(self.scrub_field(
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
                            window,
                            cx,
                        )),
                )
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
                window,
                cx,
            )
        } else if f.kind == "Bool" {
            let state = if mixed {
                CheckState::Partial
            } else {
                CheckState::from(f.value.as_ref().and_then(Value::as_bool) == Some(true))
            };
            let field = name.clone();
            let toggle = cx.listener(move |this, _: &(), _, cx| {
                this.apply(&field, Value::Bool(state != CheckState::Checked), cx);
            });
            div()
                .w_full()
                .child(
                    CheckBox::new(format!("bool-{name}"), "")
                        .aria_label(title.clone())
                        .aria_description(self.spoken_state(f, cx))
                        .state(state)
                        .zoom(self.zoom())
                        .disabled(!editable)
                        .on_toggle(move |_, window, cx| toggle(&(), window, cx)),
                )
                .into_any_element()
        } else if f.kind == "Choice" {
            let current = (!mixed)
                .then(|| text_of(f.value.as_ref()))
                .and_then(|value| f.choices.iter().position(|c| *c == value));
            let items = (0..f.choices.len()).map(|index| choice_label(f, index));
            let field = name.clone();
            let pick = cx.listener(move |this, i: &usize, _, cx| this.pick_choice(&field, *i, cx));
            let on_pick = move |i, window: &mut Window, cx: &mut App| pick(&i, window, cx);
            let id = format!("choice-{name}");
            let segments = segmented && self.segments_fit(f, label_width, trail_width, window, cx);
            let (family, size) = self.value_font(f.mono && !segments, cx);
            let height = self.control_height() / self.zoom();
            let chooser = if segments {
                SegmentedButtons::new(
                    id,
                    items.map(Segment::new).collect(),
                    current.unwrap_or(usize::MAX),
                )
                .aria_label(title.clone())
                .aria_description(self.spoken_state(f, cx))
                .height(height)
                .zoom(self.zoom())
                .disabled(!editable)
                .on_activate(on_pick)
                .into_any_element()
            } else {
                ComboBox::new(id, items.collect(), current)
                    .when(mixed, |combo| combo.display_text(mixed_text.clone()))
                    .aria_label(title.clone())
                    .aria_description(self.spoken_state(f, cx))
                    .min_width(0.0)
                    .height(height)
                    .zoom(self.zoom())
                    .disabled(!editable)
                    .when(f.choices.len() > SEGMENTED_CHOICES, |combo| {
                        combo.searchable(choice_details(f), choice_search(cx))
                    })
                    .on_select(on_pick)
                    .into_any_element()
            };
            div()
                .w_full()
                .font_family(family)
                .text_size(px(size))
                .child(chooser)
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
                .flex_row_for(pal.dir)
                .gap(px(4.0))
                .child(self.swatch(
                    Target::Colour(name.clone()),
                    text.clone(),
                    editable,
                    pal,
                    cx,
                ))
                .child(div().flex_1().min_w_0().child(self.text_box(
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
                    window,
                    cx,
                )))
                .into_any_element()
        } else if f.kind == "Point" {
            let vals = point_values(f.value.as_ref());
            let mut row = div()
                .w_full()
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(4.0));
            for (i, &value) in vals.iter().enumerate().take(2) {
                let slot = f.value.as_ref().and_then(|point| point.get(i));
                let s = Scrub {
                    value,
                    blank: mixed && slot.is_none_or(Value::is_null),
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
                    window,
                    cx,
                )));
            }
            if self.card.is_some() {
                return row.into_any_element();
            }
            let picking = self.effects.read(cx).controller().picking_point() == name;
            let field = name.clone();
            row.child(
                ToolButton::new(
                    format!("pick-{name}"),
                    "tool-crosshair",
                    tr(cx, "node-effects-pick-on-the-video"),
                )
                .checked(picking)
                .disabled(!editable)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.effects.update(cx, |e, cx| e.toggle_pick(&field, cx));
                })),
            )
            .into_any_element()
        } else if f.kind == "Style" {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            self.style_box(
                format!("style-{name}"),
                Target::Style(name.clone()),
                text,
                if mixed {
                    mixed_text.clone()
                } else {
                    String::new()
                },
                &f.choices,
                editable,
                window,
                cx,
            )
        } else if f.kind == "Font" {
            let text = if mixed {
                String::new()
            } else {
                text_of(f.value.as_ref())
            };
            self.font_box(
                Target::Font(name.clone()),
                &text,
                if mixed { &mixed_text } else { "" },
                row_title(f, cx),
                editable,
                window,
                cx,
            )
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
                window,
                cx,
            )
            .into_any_element()
        };

        if self.card.is_some() {
            return editor;
        }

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
            .flex_row_for(pal.dir)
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
                        tr(cx, "node-effects-new-seed"),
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
            let mut slot = div().size(px(CONTROL_HEIGHT)).flex_shrink_0().self_center();
            if f.changed && !is_wired {
                let field = name.clone();
                slot = slot.child(
                    tool_button(
                        format!("reset-{name}"),
                        "undo",
                        tr(cx, "node-effects-reset-to-the-default"),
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
                .ps_for(pal.dir, px(label_width + 8.0))
                .type_role(TypeRole::SMALL, cx)
                .text_color(colour)
                .child(SharedString::from(text))
        };
        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .when(f.idle, |d| d.opacity(0.5))
            .child(row);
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
        let widest = (0..f.choices.len())
            .map(|index| {
                let label = choice_label(f, index);
                measure(window, cx, &label, FontWeight::SEMIBOLD, false).ceil() + 20.0
            })
            .fold(0.0, f32::max);
        widest * f.choices.len() as f32 + 2.0
    }

    fn choice_room(&self, label_width: f32) -> f32 {
        if let Some(card) = &self.card {
            return card.width;
        }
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
        let title = row_title(f, cx);
        let mut inner = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row_for(pal.dir)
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
                    .mono_role(TypeRole::SMALL, cx)
                    .text_color(pal.muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(f.name.clone())),
            );
        }
        let label = div()
            .id(SharedString::from(format!("label-{}", f.name)))
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_row_for(pal.dir)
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
            .child(inner);
        if f.summary.is_empty() {
            return label.into_any_element();
        }
        let (summary, ink, fill) = (f.summary.clone(), pal.text, pal.raised);
        with_tooltip_content(label, move |cx| code_spans(&summary, ink, fill, cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_lines)]
    fn tag_list(
        &mut self,
        f: &FormFieldRow,
        pal: &Pal,
        window: &mut Window,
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
            let current = f.choices.iter().position(|c| *c == tag);
            let field = name.clone();
            let pick =
                cx.listener(move |this, tag: &usize, _, cx| this.pick_tag(&field, i, *tag, cx));
            let (family, size) = self.value_font(true, cx);
            let chooser = div()
                .w(px(74.0))
                .flex_shrink_0()
                .font_family(family)
                .text_size(px(size))
                .child(
                    ComboBox::new(
                        format!("tag-choice-{name}-{i}"),
                        (0..f.choices.len())
                            .map(|index| choice_label(f, index))
                            .collect(),
                        current,
                    )
                    .searchable(choice_details(f), choice_search(cx))
                    .display_text(tag.clone())
                    .aria_label(tr_args(cx, "node-effects-tag", &[&(i + 1).to_string()]))
                    .min_width(0.0)
                    .disabled(!editable)
                    .on_select(move |tag, window, cx| pick(&tag, window, cx)),
                );
            let value_el: AnyElement = if is_wired {
                let from = r.from_node.clone().unwrap_or_default();
                let node_port = tag.clone();
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(pal.dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .h(px(SMALL_CONTROL))
                            .px(px(6.0))
                            .min_w_0()
                            .flex()
                            .flex_row_for(pal.dir)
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
                                    .mono_role(TypeRole::SMALL, cx)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(r.from.clone())),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        tool_button(
                            format!("tag-goto-{i}"),
                            "go-to-selection",
                            tr_args(cx, "node-effects-go-to", &[&from]),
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
                            format!("tag-disc-{i}"),
                            "node-disconnect",
                            tr(cx, "node-effects-disconnect"),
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
                    .flex_row_for(pal.dir)
                    .gap(px(4.0))
                    .child(self.swatch(
                        Target::TagColour {
                            field: name.clone(),
                            row: i,
                        },
                        text.clone(),
                        editable,
                        pal,
                        cx,
                    ))
                    .child(div().flex_1().min_w_0().child(self.text_box(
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
                        window,
                        cx,
                    )))
                    .into_any_element()
            } else if kind == "Style" {
                let text = text_of(Some(&r.value));
                self.style_box(
                    format!("tagstyle-{name}-{i}"),
                    Target::TagText {
                        field: name.clone(),
                        row: i,
                        live: false,
                    },
                    text,
                    String::new(),
                    &f.styles,
                    editable,
                    window,
                    cx,
                )
            } else if kind == "Font" {
                self.font_box(
                    Target::TagText {
                        field: name.clone(),
                        row: i,
                        live: false,
                    },
                    &text_of(Some(&r.value)),
                    "",
                    r.meta.tag.clone(),
                    editable,
                    window,
                    cx,
                )
            } else if kind == "Text" {
                let text = text_of(Some(&r.value));
                self.text_box(
                    format!("tagtext-{name}-{i}"),
                    Target::TagText {
                        field: name.clone(),
                        row: i,
                        live: true,
                    },
                    text,
                    String::new(),
                    true,
                    false,
                    editable,
                    window,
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
                    window,
                    cx,
                )
            };
            let can_input = editable && (r.input || !Self::duplicate_input(f, i));
            let toggle = name.clone();
            let remove = name.clone();
            let row = div()
                .w_full()
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(4.0))
                .child(chooser)
                .child(div().flex_1().min_w_0().child(value_el))
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            ToolButton::new(
                                format!("tag-input-{i}"),
                                "link",
                                tr(cx, "node-effects-show-as-input"),
                            )
                            .checked(r.input)
                            .disabled(!can_input)
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.toggle_tag_input(&toggle, i, cx);
                                },
                            )),
                        )
                        .when(r.input, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                    .rounded(px(RADIUS))
                                    .border_2()
                                    .border_color(pal.accent),
                            )
                        }),
                )
                .child(
                    tool_button(
                        format!("tag-remove-{i}"),
                        "remove",
                        tr_args(cx, "node-effects-remove-tag", &[&(i + 1).to_string()]),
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
                            this: &mut Self,
                            window: &mut Window,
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
                        window,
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
                                .flex_row_for(pal.dir)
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
                                    window,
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
                                    window,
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
                                    .flex_row_for(pal.dir)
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
                                        window,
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
                                        window,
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
                            window,
                            cx,
                        ));
                    }
                    _ => {
                        let v = if arr.len() == 7 {
                            arr.clone()
                        } else {
                            fade7_values(None)
                        };
                        let mut alphas = div().w_full().flex().flex_row_for(pal.dir).gap(px(4.0));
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
                                window,
                                cx,
                            ));
                        }
                        row_col = row_col.child(alphas);
                        for r2 in 0..2 {
                            let mut times =
                                div().w_full().flex().flex_row_for(pal.dir).gap(px(4.0));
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
                                    window,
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
                icon_text_button(
                    "node-tag-add",
                    "add",
                    tr(cx, "node-effects-add-a-tag"),
                    editable,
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

/// A port's name, with a tool tip when it is wider than `room`.
fn port_name(
    row: &'static str,
    name: &str,
    room: f32,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let cut_off = measure(window, cx, name, FontWeight::NORMAL, false) > room;
    let name = SharedString::from(name.to_owned());
    let label = div()
        .id(SharedString::from(format!("{row}-{name}")))
        .min_w_0()
        .type_role(TypeRole::SMALL, cx)
        .text_color(pal.muted)
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name.clone()),
        );
    with_tooltip(label, cut_off.then_some(name))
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

impl NodeInspectorView {
    fn render_on_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let field = self.card.as_ref()?.field.clone();
        self.drawn = vec![field.clone()];
        let pal = Pal::of(cx);
        let columns = FieldColumns {
            label_width: 0.0,
            trail_width: 0.0,
            list_type: "",
        };
        let editor = self.field_editor(&field, None, columns, &pal, window, cx);
        self.drop_undrawn(window, cx);
        Some(
            control_scope(div())
                .w_full()
                .text_color(pal.text)
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::key_down))
                .child(editor)
                .child(Self::pointer_tracker(cx)),
        )
    }

    /// Follows the pointer outside the view while a value is dragged or a step button is held.
    fn pointer_tracker(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity().downgrade();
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
                        this.held_stepper = None;
                        if this.drag.is_some() || this.slider.is_some() {
                            this.mouse_up(window, cx);
                        }
                    });
                });
            },
        )
        .absolute()
        .size_0()
    }
}

impl Render for NodeInspectorView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(card) = self.render_on_card(window, cx) {
            return card.into_any_element();
        }
        let pal = Pal::of(cx);
        let (insp, form) = self.models(cx);
        let count = form.as_ref().map_or(0, |f| f.count);
        let one = count == 1 && insp.is_some();
        let editable = self.editable(cx);
        let c = self.effects.read(cx).controller();
        let has_graph = c.has_graph();
        let graph_name = c.name();
        let node_count = c.nodes().len();
        let root = div()
            .id("node-inspector")
            .relative()
            .size_full()
            .bg(pal.panel)
            .type_role(TypeRole::BODY, cx)
            .text_color(pal.text)
            .text_align_for(pal.dir)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down));
        let mut root = control_scope(root);
        if count == 0 {
            let empty = EmptyStateView::new(tr(cx, "node-effects-select-a-node-to-see"))
                .with_icon("node-editor");
            let about_graph = has_graph.then(|| {
                div()
                    .flex_none()
                    .px(panel_padding_px())
                    .pt(panel_padding_px())
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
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
                    )
            });
            let col = div()
                .size_full()
                .flex()
                .flex_col()
                .children(about_graph)
                .child(div().flex_1().min_h_0().child(empty));
            self.drop_undrawn(window, cx);
            return root.child(col).into_any_element();
        }
        let form = form.unwrap_or_else(unreachable_form);
        let fields = form.fields.clone();
        self.drawn.clone_from(&fields);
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
            probe(&row_title(f, cx), port, 10.0);
        }
        for w in &wired_rows {
            probe(&field_title(cx, &w.name), "", 10.0);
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
            .flex_row_for(pal.dir)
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
                    .fields
                    .text(&Target::Name, cx)
                    .unwrap_or_else(|| id.clone()),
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
                            window,
                            cx,
                        )),
                );
        }
        body = body.child(head);
        if one && !self.name_refusal.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .text_align_for(pal.dir.flipped())
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(pal.danger)
                    .child(SharedString::from(self.name_refusal.clone())),
            );
        }
        if !one {
            body = body.child(
                div()
                    .w_full()
                    .mono_role(TypeRole::SMALL, cx)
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
            if let Some(note) = &i.export_note {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row_for(pal.dir)
                        .items_start()
                        .gap(px(6.0))
                        .child(icon(
                            "notice-info",
                            14.0,
                            pal.accent,
                            pal.accent,
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .type_role(TypeRole::SMALL, cx)
                                .text_color(pal.muted)
                                .child(SharedString::from(note.clone())),
                        ),
                );
            }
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
                        list_type: if f.name == "colours" {
                            "colour"
                        } else {
                            &list_type
                        },
                    },
                    &pal,
                    window,
                    cx,
                ));
            }
        }
        if let Some(i) = insp.as_ref().filter(|_| one) {
            body = body.children(self.texture.show(i, &pal, window, cx));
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
                    control: FieldControl::ByKind,
                    idle: false,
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
        let only_texture =
            |i: &InspectorModel| i.values.is_empty() && i.texture.is_some() && !i.texture_kept;
        if let Some(i) = insp.as_ref().filter(|i| one && !only_texture(i)) {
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
                        .flex_row_for(pal.dir)
                        .gap(px(8.0))
                        .child(
                            port_name("value", port, label_width, &pal, window, cx)
                                .w(px(label_width))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .mono_role(TypeRole::SMALL, cx)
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
                            .flex_row_for(pal.dir)
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(label_width))
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row_for(pal.dir)
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(port_marker(t, false, &pal))
                                    .child(port_name(
                                        "output",
                                        name,
                                        label_width - 14.0,
                                        &pal,
                                        window,
                                        cx,
                                    )),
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
                        .flex_row_for(pal.dir)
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
                            .child(SharedString::from(field_title(cx, &w.port))),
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
                        .flex_row_for(pal.dir)
                        .items_start()
                        .gap(px(8.0))
                        .child(icon(role, 16.0, colour, colour, window, cx))
                        .child(text),
                );
            }
        }

        self.drop_undrawn(window, cx);
        let scrolled = div()
            .id("node-inspector-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(body.relative());
        root = root.child(scroll_area(
            div().size_full(),
            scrolled,
            ScrollBar::vertical("node-inspector-scroll-bar", &self.scroll),
        ));
        root = root.children(self.colours.clone());
        root.child(Self::pointer_tracker(cx)).into_any_element()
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

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, SettingsEntity, WorkspaceEntity, WorkspaceHandle, register_shell_window,
    };

    use super::*;

    fn open_inspector(
        cx: &mut TestAppContext,
    ) -> (
        Entity<NodeInspectorView>,
        Entity<NodeEffects>,
        &mut VisualTestContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(WorkspaceHandle(workspace.clone()));
        });
        workspace.update(cx, |w, cx| w.create_new_in(WindowId(0), cx));
        let (view, cx) = cx.add_window_view(|window, cx| {
            register_shell_window(window, cx);
            NodeInspectorView::new(window, cx)
        });
        let effects = view.read_with(cx, |v, _| v.effects.clone());
        cx.run_until_parked();
        (view, effects, cx)
    }

    #[gpui::test]
    fn a_selection_of_nodes_keeps_what_was_not_edited(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
        });
        let (view, effects, cx) = open_inspector(cx);
        let add = |node_type: &str, fields: [(&str, Value); 2], cx: &mut VisualTestContext| {
            let node = effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| {
                    let node = c.add_node(node_type, 0.0, 0.0, None, None, s)?;
                    for (field, value) in fields {
                        c.set_field(&node, field, &value, s);
                    }
                    Some(node)
                })
            });
            node.flatten().expect("added")
        };
        effects.update(cx, |e, cx| {
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, s| c.new_graph(s)), Some(true));
        });
        let select = |nodes: &[&String], cx: &mut VisualTestContext| {
            let nodes = nodes.iter().map(|node| (*node).clone()).collect();
            effects.update(cx, |e, cx| {
                e.controller_mut(cx).set_selection(nodes);
                e.request(NodeEffectsEvent::Changed, cx);
            });
            cx.run_until_parked();
        };
        let written = |node: &str, field: &str, cx: &VisualTestContext| {
            effects.read_with(cx, |e, _| {
                let nodes = e.controller().view().expect("open").nodes;
                let node = nodes.into_iter().find(|n| n.id == node).expect("kept");
                node.fields.get(field).cloned()
            })
        };
        let write = |target: Target, text: &str, cx: &mut VisualTestContext| {
            view.update_in(cx, |v, window, cx| {
                window.activate_window();
                v.fields.focus(&target, window, cx);
            });
            cx.run_until_parked();
            cx.simulate_input(text);
            view.update(cx, |v, cx| v.finish_typing(cx));
            cx.run_until_parked();
        };
        let slot = |field: &str, slot, typed| Target::Scrub {
            field: field.to_owned(),
            slot: Slot::Index(slot),
            typed,
        };

        let pos = |x: i64, y: i64| [("tag", json!("pos")), ("point", json!([x, y]))];
        let near = add("tags.tag", pos(100, 200), cx);
        let far = add("tags.tag", pos(300, 400), cx);
        select(&[&near, &far], cx);
        write(slot("point", 0, true), "50", cx);
        assert_eq!(written(&near, "point", cx), Some(json!([50, 200])));
        assert_eq!(written(&far, "point", cx), Some(json!([50, 400])));
        for _ in 0..2 {
            view.update(cx, |v, cx| {
                v.step_by(&slot("point", 0, true), 1.0, false, cx)
            });
            cx.run_until_parked();
        }
        assert_eq!(written(&near, "point", cx), Some(json!([52, 200])));
        assert_eq!(written(&far, "point", cx), Some(json!([52, 400])));

        let fade = json!([255, 0, 255, 0, 300, 700, 1000]);
        let fade = add("tags.tag", [("tag", json!("fade")), ("fade", fade)], cx);
        select(&[&fade], cx);
        write(slot("fade", 4, false), "500", cx);
        let typed = json!([255, 0, 255, 0, 500, 700, 1000]);
        assert_eq!(written(&fade, "fade", cx), Some(typed));

        let colour = |hex: &str| [("tag", json!("1c")), ("colour", json!(hex))];
        let red = add("tags.tag", colour("#FF0000"), cx);
        let blue = add("tags.tag", colour("#0000FF"), cx);
        select(&[&red, &blue], cx);
        view.update(cx, |v, cx| {
            v.choose_colour(Target::Colour("colour".to_owned()), "", None, cx);
            v.colour_picked(TagColour::rgb(1, 2, 3), cx);
            let shown = v.effects.read(cx).controller();
            let shown = shown.selected_field_values("colour");
            assert!(shown.iter().all(|(_, c)| *c == Some(json!("#010203"))));
            let colours = v.colours.clone().expect("installed");
            colours.update(cx, |colours, cx| colours.cancel(cx));
        });
        cx.run_until_parked();
        assert_eq!(written(&red, "colour", cx), Some(json!("#FF0000")));
        assert_eq!(written(&blue, "colour", cx), Some(json!("#0000FF")));
    }

    #[gpui::test]
    fn a_typed_number_goes_to_the_node_it_was_typed_for(cx: &mut TestAppContext) {
        let (view, effects, cx) = open_inspector(cx);
        let [first, second] = effects.update(cx, |e, cx| {
            e.set_mode(true, cx);
            assert_eq!(e.edit(cx, |c, s| c.new_graph(s)), Some(true));
            [(); 2].map(|()| {
                e.with_document(cx, |c, s| {
                    c.add_node("values.number", 0.0, 0.0, None, None, s)
                })
                .flatten()
                .expect("added")
            })
        });
        let select = |node: &str, cx: &mut TestAppContext| {
            effects.update(cx, |e, cx| {
                e.controller_mut(cx).set_selection(vec![node.to_owned()]);
                e.request(NodeEffectsEvent::Changed, cx);
            });
            cx.run_until_parked();
        };
        select(&first, cx);
        cx.run_until_parked();

        let number = Target::Scrub {
            field: "value".to_owned(),
            slot: Slot::Whole,
            typed: true,
        };
        view.update_in(cx, |v, window, cx| {
            window.activate_window();
            v.fields.focus(&number, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_input("42");
        select(&second, cx);
        let value = |cx: &TestAppContext| {
            view.read_with(cx, |v, cx| {
                number_of(v.field("value", cx).expect("shown").value.as_ref())
            })
        };
        assert_eq!(value(cx), 0.0);
        select(&first, cx);
        assert_eq!(value(cx), 42.0);

        let field = |node: &str, cx: &App| {
            let effects = effects.read(cx);
            let document = effects.document(cx).expect("open");
            effects.controller().card_field(node, "value", document)
        };
        let card = view.update_in(cx, |_, window, cx| {
            let field = field(&second, cx).expect("a field");
            cx.new(|cx| NodeInspectorView::on_card(second.clone(), field, window, cx))
        });
        card.update(cx, |card, cx| card.apply_typed("value", "7", cx));
        assert_eq!(value(cx), 42.0);
        let on_card = cx.read(|cx| field(&second, cx)).expect("a field");
        assert_eq!(number_of(on_card.value.as_ref()), 7.0);
    }
}
