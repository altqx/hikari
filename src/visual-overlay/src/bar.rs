use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, EntityId, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::{MediaSessionHandle, WorkspaceHandle};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{Family, ToolOption, ToolOptionKind, ToolValue, ValueEdit};

use crate::controller::VisualToolsHandle;
use crate::guide::render_guide;
use crate::rail::{SharedHint, observe_visual_sources};
use crate::views::{
    entry_text, family_hint, group_label_text, option_tooltip_text, translate, translate_count,
};
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, below, beside, bounds_probe, chevron, combo_list, icon,
    popup_menu, separator, tip_builder, tool_button, widest_label,
};

mod column;

const GROUP_SPACING: f32 = 6.0;
const ITEM_SPACING: f32 = 3.0;
const ROW_SPACING: f32 = 4.0;
const BUTTON: f32 = 24.0;
pub(crate) const BAR_HEIGHT: f32 = 32.0;

#[derive(Clone)]
enum Item {
    Opt(ToolOption),
    Val(ToolValue),
}

#[derive(Clone)]
struct Segment {
    group: String,
    items: Vec<Item>,
}

fn group_runs(items: Vec<Item>, group_of: impl Fn(&Item) -> &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for item in items {
        let group = group_of(&item).to_owned();
        match out.last_mut() {
            Some(last) if last.group == group => last.items.push(item),
            _ => out.push(Segment {
                group,
                items: vec![item],
            }),
        }
    }
    out
}

fn item_group(item: &Item) -> &str {
    match item {
        Item::Opt(o) => &o.group,
        Item::Val(v) => &v.group,
    }
}

fn ordered_segments(options: &[ToolOption], values: &[ToolValue]) -> Vec<Segment> {
    let before: Vec<Item> = options
        .iter()
        .filter(|o| !o.after_values)
        .cloned()
        .map(Item::Opt)
        .collect();
    let after: Vec<Item> = options
        .iter()
        .filter(|o| o.after_values)
        .cloned()
        .map(Item::Opt)
        .collect();
    let mut head = group_runs(before, item_group);
    let mut vals = group_runs(values.iter().cloned().map(Item::Val).collect(), item_group);
    if let (Some(last), Some(first)) = (head.last_mut(), vals.first())
        && !last.group.is_empty()
        && last.group == first.group
    {
        let first = vals.remove(0);
        last.items.extend(first.items);
    }
    head.extend(vals);
    head.extend(group_runs(after, item_group));
    head
}

fn format_number(v: f64) -> String {
    let rounded = (v * 1000.0).round() / 1000.0;
    if rounded == rounded.trunc() {
        format!("{}", rounded as i64)
    } else {
        let s = format!("{rounded:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[derive(Clone)]
enum Popup {
    Choice { name: String, at: Point<Pixels> },
    Tags(TagPicker),
    Guide { at: Point<Pixels> },
}

#[derive(Clone)]
struct TagPicker {
    name: String,
    at: Point<Pixels>,
    search: String,
    highlighted: i32,
    more_open: bool,
}

struct Edit {
    name: String,
    draft: String,
    caret: usize,
    all: bool,
    edited: bool,
}

struct Scrub {
    name: String,
    last_x: f32,
    current: f64,
    step: f64,
    active: bool,
    sent: String,
}

/// Option and value row for the active visual tool, drawn above the Video transport the way
/// qt-final `VisualToolBar` lays it out: grouped segments folding into "More options", the
/// guide button, and the batch picker.
pub struct VisualSubBar {
    subs: Option<Vec<Subscription>>,
    session: Option<(EntityId, Subscription)>,
    focus: Option<FocusHandle>,
    blur: Option<Subscription>,
    area: BoundsCell,
    picker: BoundsCell,
    widths: Vec<BoundsCell>,
    anchors: HashMap<String, BoundsCell>,
    popup: Option<Popup>,
    more: Option<Point<Pixels>>,
    edit: Option<Edit>,
    scrub: Option<Scrub>,
    hint: SharedHint,
    family: Family,
    column: bool,
}

impl Default for VisualSubBar {
    fn default() -> Self {
        Self::with_hint(SharedHint::default())
    }
}

fn cell() -> BoundsCell {
    Rc::new(Cell::new(Bounds::default()))
}

impl VisualSubBar {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_hint(hint: SharedHint) -> Self {
        Self {
            subs: None,
            session: None,
            focus: None,
            blur: None,
            area: cell(),
            picker: cell(),
            widths: Vec::new(),
            anchors: HashMap::new(),
            popup: None,
            more: None,
            edit: None,
            scrub: None,
            hint,
            family: Family::Crosshair,
            column: false,
        }
    }

    pub(crate) fn inspector() -> Self {
        Self {
            column: true,
            ..Self::default()
        }
    }

    fn scrub_tracker(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let move_this = this.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = move_this.update(cx, |bar, cx| {
                            if ev.dragging() {
                                let x = f32::from(ev.position.x);
                                bar.scrub_move(x, ev.modifiers.shift, cx);
                            } else {
                                bar.scrub_end(cx);
                            }
                        });
                    }
                });
                let up_this = this.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = up_this.update(cx, |bar, cx| bar.scrub_end(cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    fn anchor(&mut self, key: &str) -> BoundsCell {
        self.anchors
            .entry(key.to_owned())
            .or_insert_with(cell)
            .clone()
    }

    fn controller(cx: &App) -> Option<Entity<crate::VisualToolsController>> {
        cx.try_global::<VisualToolsHandle>().map(|h| h.0.clone())
    }

    fn observe_session(&mut self, cx: &mut Context<Self>) {
        let current = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|w| w.0.read(cx).active_session_entity());
        match (current, &self.session) {
            (Some(ent), Some((id, _))) if ent.entity_id() == *id => {}
            (Some(ent), _) => {
                let id = ent.entity_id();
                let sub = cx.observe(&ent, |_, _, cx| cx.notify());
                self.session = Some((id, sub));
            }
            (None, _) => self.session = None,
        }
    }

    pub(crate) fn ensure_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(f) = &self.focus {
            return f.clone();
        }
        let f = cx.focus_handle();
        self.blur = Some(cx.on_blur(&f, window, |this, _window, cx| {
            this.edit = None;
            cx.notify();
        }));
        self.focus = Some(f.clone());
        f
    }

    fn set_option(name: &str, value: i32, window: &mut Window, cx: &mut App) {
        if let Some(ctrl) = Self::controller(cx) {
            ctrl.update(cx, |c, cx| {
                c.set_option_in(name, value, Some(window), cx);
            });
        }
    }

    fn preview_option(name: &str, index: i32, cx: &mut App) {
        if let Some(ctrl) = Self::controller(cx) {
            ctrl.update(cx, |c, cx| c.preview_option(name, index, cx));
        }
    }

    fn set_value(name: &str, text: &str, edit: ValueEdit, cx: &mut App) -> bool {
        Self::controller(cx)
            .is_some_and(|ctrl| ctrl.update(cx, |c, cx| c.set_value(name, text, edit, cx)))
    }

    fn mark_value(name: &str, cx: &mut App) {
        if let Some(ctrl) = Self::controller(cx) {
            ctrl.update(cx, |c, cx| {
                c.mark_value(name, cx);
            });
        }
    }

    fn escape(cx: &mut App) {
        if let Some(ctrl) = Self::controller(cx) {
            ctrl.update(cx, |c, cx| {
                c.escape(cx);
            });
        }
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        if let Some(Popup::Choice { name, .. }) = self.popup.take() {
            Self::preview_option(&name, -1, cx);
        }
        cx.notify();
    }

    fn press_outside_popover(&mut self) {
        let list_open = matches!(self.popup, Some(Popup::Choice { .. } | Popup::Tags(_)));
        if !list_open {
            self.popup = None;
            self.more = None;
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "escape" && self.edit.is_none() {
            match self.popup {
                Some(Popup::Choice { .. } | Popup::Guide { .. }) => {
                    self.close_popup(cx);
                    return;
                }
                None if self.more.take().is_some() => {
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        if let Some(Popup::Tags(picker)) = self.popup.as_mut() {
            let ks = &ev.keystroke;
            match ks.key.as_str() {
                "escape" => {
                    self.popup = None;
                }
                "backspace" => {
                    picker.search.pop();
                    picker.highlighted = -1;
                }
                "up" | "down" => {
                    picker.highlighted += if ks.key == "up" { -1 } else { 1 };
                }
                "enter" => {
                    let name = picker.name.clone();
                    let chosen = picker.highlighted;
                    self.popup = None;
                    if chosen >= 0 {
                        window.defer(cx, move |window, cx| {
                            Self::set_option(&name, chosen, window, cx)
                        });
                    }
                }
                _ => {
                    if let Some(ch) = ks.key_char.as_deref()
                        && !ks.modifiers.control
                        && !ks.modifiers.alt
                    {
                        picker.search.push_str(ch);
                        picker.highlighted = -1;
                    } else {
                        return;
                    }
                }
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(edit) = self.edit.as_mut() else {
            if ev.keystroke.key == "enter" && self.popup.is_none() && self.more.take().is_some() {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        };
        let ks = &ev.keystroke;
        let plain = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        match ks.key.as_str() {
            "escape" => {
                let edited = edit.edited;
                self.edit = None;
                window.blur(cx);
                if !edited {
                    Self::escape(cx);
                }
            }
            "enter" => {
                let name = edit.name.clone();
                let text = edit.draft.clone();
                self.edit = None;
                self.more = None;
                Self::set_value(&name, &text, ValueEdit::Commit, cx);
            }
            "backspace" => {
                edit.edited = true;
                if edit.all {
                    edit.draft.clear();
                    edit.caret = 0;
                    edit.all = false;
                } else if edit.caret > 0 {
                    let prev = edit.draft[..edit.caret]
                        .char_indices()
                        .last()
                        .map_or(0, |(i, _)| i);
                    edit.draft.replace_range(prev..edit.caret, "");
                    edit.caret = prev;
                }
            }
            "delete" => {
                edit.edited = true;
                if edit.all {
                    edit.draft.clear();
                    edit.caret = 0;
                    edit.all = false;
                } else if edit.caret < edit.draft.len() {
                    let next = edit.draft[edit.caret..]
                        .char_indices()
                        .nth(1)
                        .map_or(edit.draft.len(), |(i, _)| edit.caret + i);
                    edit.draft.replace_range(edit.caret..next, "");
                }
            }
            "left" => {
                edit.all = false;
                edit.caret = edit.draft[..edit.caret]
                    .char_indices()
                    .last()
                    .map_or(0, |(i, _)| i);
            }
            "right" => {
                edit.all = false;
                edit.caret = edit.draft[edit.caret..]
                    .char_indices()
                    .nth(1)
                    .map_or(edit.draft.len(), |(i, _)| edit.caret + i);
            }
            "home" => {
                edit.all = false;
                edit.caret = 0;
            }
            "end" => {
                edit.all = false;
                edit.caret = edit.draft.len();
            }
            "a" if ks.modifiers.control || ks.modifiers.platform => {
                edit.all = true;
            }
            _ => {
                let Some(ch) = ks.key_char.as_deref().filter(|c| !c.is_empty() && plain) else {
                    return;
                };
                if edit.all {
                    edit.draft.clear();
                    edit.caret = 0;
                    edit.all = false;
                }
                edit.edited = true;
                edit.draft.insert_str(edit.caret, ch);
                edit.caret += ch.len();
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn scrub_move(&mut self, x: f32, shift: bool, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub.as_mut() else {
            return;
        };
        let dx = x - scrub.last_x;
        if !scrub.active && dx.abs() < 3.0 {
            return;
        }
        scrub.last_x = x;
        scrub.active = true;
        let step = scrub.step * if shift { 0.1 } else { 1.0 };
        let next = scrub.current + f64::from(dx.round()) * step;
        let text = format_number(next);
        if text == scrub.sent {
            return;
        }
        let name = scrub.name.clone();
        if !Self::set_value(&name, &text, ValueEdit::Sample, cx) {
            return;
        }
        if let Some(scrub) = self.scrub.as_mut() {
            scrub.current = next;
            scrub.sent = text;
        }
        cx.notify();
    }

    fn scrub_end(&mut self, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub.take() else {
            return;
        };
        if scrub.active && !scrub.sent.is_empty() {
            Self::set_value(&scrub.name, &scrub.sent, ValueEdit::Commit, cx);
        }
        cx.notify();
    }

    fn render_option(
        &mut self,
        opt: &ToolOption,
        live: bool,
        enabled_tools: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let enabled = opt.enabled && enabled_tools;
        let tooltip = if opt.tooltip_key.is_empty() {
            opt.name.clone()
        } else {
            option_tooltip_text(&opt.tooltip_key, cx)
        };
        let title: SharedString = tooltip.split('\n').next().unwrap_or("").to_owned().into();
        let id_base = format!(
            "visual-option-{}-{}",
            opt.name,
            if live { "l" } else { "m" }
        );
        match opt.kind {
            ToolOptionKind::Toggle | ToolOptionKind::Action => {
                let name = opt.name.clone();
                let toggle = opt.kind == ToolOptionKind::Toggle;
                let next = if toggle { i32::from(!opt.checked) } else { 1 };
                let mut b = tool_button(
                    SharedString::from(id_base),
                    &opt.icon_role,
                    BUTTON,
                    toggle && opt.checked,
                    enabled,
                    window,
                    cx,
                );
                b = if toggle {
                    b.a11y_checkbox(title, opt.checked)
                } else {
                    b.a11y_button(title)
                };
                if live {
                    b = b.tooltip(tip_builder(tooltip));
                    if enabled {
                        b = b.on_click(move |_, window, cx| {
                            Self::set_option(&name, next, window, cx)
                        });
                    }
                }
                b.into_any_element()
            }
            ToolOptionKind::Switch => {
                let mut row = div().flex().flex_row().items_center().h(px(BUTTON));
                for (ix, choice) in opt.choices.iter().enumerate() {
                    let chosen = ix as i32 == opt.index;
                    let text = entry_text(choice, cx);
                    let mut seg = div()
                        .id(SharedString::from(format!("{id_base}-{ix}")))
                        .h(px(BUTTON))
                        .px(px(10.0))
                        .when(ix > 0, |d| d.ml(px(-1.0)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(2.0))
                        .border_1()
                        .bg(if chosen { p.accent } else { p.raised })
                        .border_color(if chosen {
                            p.accent
                        } else if enabled {
                            p.control
                        } else {
                            p.line
                        })
                        .text_color(if chosen {
                            p.on_accent
                        } else if enabled {
                            p.text
                        } else {
                            p.disabled
                        })
                        .a11y_checkbox(text.clone(), chosen)
                        .child(text);
                    if live {
                        if ix == 0 {
                            seg = seg.tooltip(tip_builder(tooltip.clone()));
                        }
                        if enabled && !chosen {
                            let hover = p.hover;
                            seg = seg.hover(move |s| s.bg(hover));
                            let name = opt.name.clone();
                            seg = seg.on_click(move |_, window, cx| {
                                Self::set_option(&name, ix as i32, window, cx);
                            });
                        }
                    }
                    row = row.child(seg);
                }
                row.into_any_element()
            }
            ToolOptionKind::Choice => {
                self.render_choice(opt, live, enabled, id_base, tooltip, window, cx)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_choice(
        &mut self,
        opt: &ToolOption,
        live: bool,
        enabled: bool,
        id_base: String,
        tooltip: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let current_ix = opt.index;
        let current = usize::try_from(current_ix)
            .ok()
            .and_then(|i| opt.choices.get(i))
            .cloned()
            .unwrap_or_default();
        let open = live
            && match &self.popup {
                Some(Popup::Choice { name, .. }) => *name == opt.name,
                Some(Popup::Tags(t)) => t.name == opt.name,
                _ => false,
            };
        let anchor = self.anchor(&opt.name);
        let fg = if enabled { p.text } else { p.disabled };
        let arrow = chevron(fg);
        let title: SharedString = tooltip.split('\n').next().unwrap_or("").to_owned().into();

        let mut button = if opt.searchable {
            let note = usize::try_from(current_ix)
                .ok()
                .and_then(|i| opt.notes.get(i))
                .cloned()
                .unwrap_or_default();
            let mut row = div()
                .id(SharedString::from(id_base))
                .h(px(BUTTON))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .pl(px(6.0))
                .pr(px(20.0))
                .rounded(px(2.0))
                .border_1()
                .bg(p.raised)
                .border_color(if open {
                    p.accent
                } else if enabled {
                    p.control
                } else {
                    p.line
                })
                .text_color(fg);
            if let Some(el) = icon("search", 16.0, p.roles.text(), window, cx) {
                row = row.child(el);
            }
            row.child(widest_label(current.clone(), opt.choices.clone(), 140.0))
                .child(
                    widest_label(note, opt.notes.clone(), 70.0)
                        .font_family("monospace")
                        .text_size(px(11.0))
                        .text_color(p.muted),
                )
                .child(arrow)
        } else if opt.icon_role.is_empty() || !opt.group.is_empty() {
            let entry = |i: usize, cx: &App| {
                let last = opt.choices.len().saturating_sub(1);
                if opt.list_ends && i == 0 {
                    translate(cx, "visual-tools-free-drawing").to_string()
                } else if opt.list_ends && i == last && i > 0 {
                    translate(cx, "visual-tools-edit-shapes-ecfb0fcf").to_string()
                } else {
                    entry_text(&opt.choices[i], cx)
                }
            };
            let text = usize::try_from(current_ix)
                .ok()
                .filter(|&i| i < opt.choices.len())
                .map(|i| entry(i, cx))
                .unwrap_or_default();
            let entries = (0..opt.choices.len()).map(|i| entry(i, cx)).collect();
            div()
                .id(SharedString::from(id_base))
                .h(px(BUTTON))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .pl(px(8.0))
                .pr(px(6.0))
                .rounded(px(2.0))
                .border_1()
                .bg(p.raised)
                .border_color(if open {
                    p.accent
                } else if enabled {
                    p.control
                } else {
                    p.line
                })
                .text_color(fg)
                .child(widest_label(text, entries, 200.0))
                .child(arrow)
        } else {
            let checked = opt.list_ends && current_ix > 0;
            let mut b = tool_button(
                SharedString::from(id_base),
                &opt.icon_role,
                BUTTON,
                checked,
                enabled,
                window,
                cx,
            );
            if open {
                b = b.border_1().border_color(p.accent);
            }
            b
        };
        button = button
            .relative()
            .role(gpui::accesskit::Role::ComboBox)
            .aria_label(title)
            .child(bounds_probe(anchor.clone(), None));
        if !live {
            return button.into_any_element();
        }
        if !open {
            let tip = if opt.searchable || !opt.group.is_empty() || current.is_empty() {
                tooltip
            } else if opt.list_ends {
                if current_ix > 0 {
                    let mut args = hikari_i18n::FluentArgs::new();
                    args.set("arg1", current.clone());
                    let shape = cx
                        .try_global::<hikari_shell::I18nHandle>()
                        .map(|h| h.0.read(cx).format("visual-tools-shape-c77811d1", &args))
                        .unwrap_or_else(|| format!("Shape: {current}"));
                    format!("{shape}\n{tooltip}")
                } else {
                    tooltip
                }
            } else {
                format!("{}\n{tooltip}", entry_text(&current, cx))
            };
            button = button.tooltip(tip_builder(tip));
        }
        if enabled {
            let name = opt.name.clone();
            let searchable = opt.searchable;
            button = button.on_click(cx.listener(move |this, _, _window, cx| {
                if this.popup.is_some() {
                    this.close_popup(cx);
                    return;
                }
                let at = below(anchor.get());
                this.popup = Some(if searchable {
                    Popup::Tags(TagPicker {
                        name: name.clone(),
                        at,
                        search: String::new(),
                        highlighted: current_ix,
                        more_open: false,
                    })
                } else {
                    Popup::Choice {
                        name: name.clone(),
                        at,
                    }
                });
                cx.notify();
            }));
        }
        button.into_any_element()
    }

    fn render_value(
        &mut self,
        val: &ToolValue,
        live: bool,
        enabled_tools: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let shown = val.editable || !val.text.is_empty();
        let scrubbing = live
            && self
                .scrub
                .as_ref()
                .is_some_and(|s| s.name == val.name && s.active);
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ITEM_SPACING))
            .flex_shrink_0();
        if val.swatch != 0 {
            row = row.child(
                div()
                    .w(px(22.0))
                    .h(px(22.0))
                    .mr(px(3.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(p.control)
                    .bg(crate::paint::argb_to_rgba(val.swatch | 0xff00_0000)),
            );
        }
        if val.editable && val.marked {
            row = row.child(div().text_size(px(9.0)).text_color(p.accent).child("◆"));
        }
        if matches!(val.icon_role.as_str(), "shift-by-x" | "shift-by-y")
            && let Some(el) = icon(&val.icon_role, 16.0, p.roles.text(), window, cx)
        {
            row = row.child(el);
        }
        let label = SharedString::from(group_label_text(&val.label, cx));
        let mut label_el = div()
            .id(SharedString::from(format!(
                "visual-value-label-{}-{}",
                val.name,
                if live { "l" } else { "m" }
            )))
            .text_color(if scrubbing { p.accent } else { p.muted })
            .when(!shown, |d| d.invisible())
            .child(label.clone());
        if val.editable && enabled_tools {
            label_el = label_el
                .border_b_1()
                .border_dashed()
                .border_color(if scrubbing { p.accent } else { p.control })
                .cursor(gpui::CursorStyle::ResizeLeftRight);
            if live {
                let name = val.name.clone();
                let text = val.text.clone();
                let step = if val.step > 0.0 { val.step } else { 1.0 };
                label_el = label_el.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        Self::mark_value(&name, cx);
                        let focus = this.ensure_focus(window, cx);
                        window.focus(&focus, cx);
                        this.edit = None;
                        this.scrub = Some(Scrub {
                            name: name.clone(),
                            last_x: f32::from(ev.position.x),
                            current: text.trim().parse::<f64>().unwrap_or(0.0),
                            step,
                            active: false,
                            sent: String::new(),
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            }
        }
        row = row.child(label_el);

        if val.editable {
            let editing = live && self.edit.as_ref().is_some_and(|e| e.name == val.name);
            let (text, caret, all) = match (&self.edit, editing) {
                (Some(e), true) => (e.draft.clone(), Some(e.caret), e.all),
                _ => (
                    self.scrub
                        .as_ref()
                        .filter(|s| live && s.name == val.name && s.active)
                        .map_or_else(|| val.text.clone(), |s| s.sent.clone()),
                    None,
                    false,
                ),
            };
            let mut content = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .flex_1();
            match caret {
                Some(at) => {
                    let (before, after) = text.split_at(at.min(text.len()));
                    let before_el = div().child(SharedString::from(before.to_owned()));
                    content = content
                        .child(if all {
                            before_el.bg(p.select)
                        } else {
                            before_el
                        })
                        .child(div().w(px(1.0)).h(px(14.0)).bg(p.text))
                        .child(SharedString::from(after.to_owned()));
                }
                None => content = content.child(SharedString::from(text)),
            }
            let unit = val.unit.clone();
            let mut field = div()
                .id(SharedString::from(format!(
                    "visual-value-{}-{}",
                    val.name,
                    if live { "l" } else { "m" }
                )))
                .h(px(BUTTON))
                .w(px(78.0
                    + if unit.is_empty() {
                        0.0
                    } else {
                        7.0 * unit.chars().count() as f32 + 4.0
                    }))
                .pl(px(8.0))
                .pr(px(6.0))
                .gap(px(4.0))
                .flex()
                .flex_row()
                .items_center()
                .rounded(px(ThemeMetrics::RADIUS))
                .border_1()
                .bg(p.field)
                .border_color(if !enabled_tools {
                    p.disabled
                } else if editing {
                    p.accent
                } else {
                    p.control
                })
                .text_color(if enabled_tools { p.text } else { p.disabled })
                .role(gpui::accesskit::Role::TextInput)
                .aria_label(label)
                .child(content);
            if !unit.is_empty() {
                field = field.child(div().text_color(p.muted).child(unit));
            }
            if live && enabled_tools {
                let hover = p.text;
                if !editing {
                    field = field.hover(move |s| s.border_color(hover));
                }
                let name = val.name.clone();
                let text = val.text.clone();
                field = field.cursor(gpui::CursorStyle::IBeam).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        if this.edit.as_ref().is_some_and(|e| e.name == name) {
                            if let Some(e) = this.edit.as_mut() {
                                e.all = false;
                            }
                            cx.notify();
                            return;
                        }
                        Self::mark_value(&name, cx);
                        let focus = this.ensure_focus(window, cx);
                        window.focus(&focus, cx);
                        this.edit = Some(Edit {
                            name: name.clone(),
                            draft: text.clone(),
                            caret: text.len(),
                            all: true,
                            edited: false,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                );
            }
            row = row.child(field);
        } else {
            row = row.child(
                div()
                    .min_w(px(44.0))
                    .mr(px(4.0))
                    .flex()
                    .justify_end()
                    .text_color(p.text)
                    .when(!shown, |d| d.invisible())
                    .child(SharedString::from(val.text.clone())),
            );
        }
        row.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_segment(
        &mut self,
        seg: &Segment,
        index: usize,
        live: bool,
        in_popover: bool,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = Palette::of(cx);
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(26.0))
            .gap(px(ITEM_SPACING))
            .flex_shrink_0();
        if index > 0 && !in_popover {
            row = row.child(separator(&p));
        }
        if !seg.group.is_empty() {
            row = row.child(
                div()
                    .mr(px(3.0))
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(SharedString::from(group_label_text(&seg.group, cx))),
            );
        }
        for item in &seg.items {
            row = row.child(match item {
                Item::Opt(o) => self.render_option(o, live, enabled, window, cx),
                Item::Val(v) => self.render_value(v, live, enabled, window, cx),
            });
        }
        row
    }

    fn render_choice_menu(
        &self,
        opt: &ToolOption,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if opt.icon_role.is_empty() {
            let width = self
                .anchors
                .get(&opt.name)
                .map_or(px(0.0), |b| b.get().size.width);
            let entries = opt.choices.iter().map(|c| entry_text(c, cx)).collect();
            let name = opt.name.clone();
            let this = cx.entity().downgrade();
            return combo_list(
                at,
                width,
                entries,
                usize::try_from(opt.index).ok(),
                Rc::new(move |ix, window, cx| Self::set_option(&name, ix as i32, window, cx)),
                Rc::new(move |_window, cx| {
                    let _ = this.update(cx, |bar, cx| bar.close_popup(cx));
                }),
                cx,
            )
            .into_any_element();
        }
        let n = opt.choices.len();
        let mut order: Vec<usize> = (0..n).collect();
        let action = opt.list_ends && n > 1;
        let entries: Vec<MenuEntry> = order
            .iter_mut()
            .map(|&mut ix| {
                let is_action = action && ix == n - 1;
                let text = if opt.list_ends && ix == 0 {
                    translate(cx, "visual-tools-free-drawing").to_string()
                } else if is_action {
                    translate(cx, "visual-tools-edit-shapes-ecfb0fcf").to_string()
                } else {
                    entry_text(&opt.choices[ix], cx)
                };
                let mut e = MenuEntry::new(text);
                if is_action {
                    e.icon = Some("edit".into());
                    e.separator_before = true;
                } else {
                    e.checked = Some(ix as i32 == opt.index);
                    let role = opt.choice_roles.get(ix).cloned().unwrap_or_default();
                    if matches!(
                        role.as_str(),
                        "shape-unite" | "shape-subtract" | "shape-intersect" | "shape-exclude"
                    ) {
                        e.icon = Some(role.into());
                    }
                }
                e
            })
            .collect();
        let name = opt.name.clone();
        let hover_name = opt.name.clone();
        let this = cx.entity().downgrade();
        popup_menu(
            "visual-option-menu",
            at,
            entries,
            Rc::new(move |ix, window, cx| Self::set_option(&name, ix as i32, window, cx)),
            Some(Rc::new(move |ix, _window, cx| {
                Self::preview_option(&hover_name, ix.map_or(-1, |i| i as i32), cx);
            })),
            Rc::new(move |_window, cx| {
                let _ = this.update(cx, |bar, cx| bar.close_popup(cx));
            }),
            window,
            cx,
        )
        .into_any_element()
    }

    fn render_tag_picker(
        &self,
        opt: &ToolOption,
        picker: &TagPicker,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = Palette::of(cx);
        let q = picker.search.trim().trim_start_matches('\\').to_lowercase();
        let section_of = |i: usize| opt.sections.get(i).copied().unwrap_or(0);
        enum Row {
            Section {
                title: String,
                count: usize,
                open: bool,
                folds: bool,
            },
            Entry(usize),
        }
        let mut rows = Vec::new();
        if !q.is_empty() {
            for (i, name) in opt.choices.iter().enumerate() {
                let tag = opt
                    .notes
                    .get(i)
                    .map(|n| n.trim_start_matches('\\').to_lowercase())
                    .unwrap_or_default();
                if name.to_lowercase().contains(&q) || tag.contains(&q) {
                    rows.push(Row::Entry(i));
                }
            }
        } else {
            for (s, section) in opt.section_names.iter().enumerate() {
                let members: Vec<usize> = (0..opt.choices.len())
                    .filter(|&i| section_of(i) == s as i32)
                    .collect();
                if members.is_empty() {
                    continue;
                }
                let folds = section == "More";
                let open = !folds
                    || picker.more_open
                    || members.contains(&usize::try_from(opt.index).unwrap_or(usize::MAX));
                let title = match section.as_str() {
                    "Common" => translate(cx, "visual-tools-common").to_string(),
                    "More" => translate(cx, "visual-tools-more").to_string(),
                    "Your tags" => translate(cx, "visual-tools-your-tags").to_string(),
                    other => other.to_owned(),
                };
                rows.push(Row::Section {
                    title,
                    count: members.len(),
                    open,
                    folds,
                });
                if open {
                    rows.extend(members.into_iter().map(Row::Entry));
                }
            }
        }
        let entries: Vec<usize> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Entry(i) => Some(*i),
                Row::Section { .. } => None,
            })
            .collect();
        let highlighted =
            if picker.highlighted >= 0 && entries.contains(&(picker.highlighted as usize)) {
                picker.highlighted as usize
            } else if !q.is_empty() {
                entries.first().copied().unwrap_or(usize::MAX)
            } else {
                usize::try_from(opt.index).unwrap_or(usize::MAX)
            };
        let search_text = if picker.search.is_empty() {
            div()
                .text_color(p.muted)
                .child(translate(cx, "visual-tools-search-tags"))
        } else {
            div()
                .text_color(p.text)
                .child(SharedString::from(picker.search.clone()))
        };
        let mut list = div()
            .id("visual-tag-picker-rows")
            .flex()
            .flex_col()
            .max_h(px(24.0 * 14.0))
            .overflow_y_scroll();
        for row in rows {
            match row {
                Row::Section {
                    title,
                    count,
                    open,
                    folds,
                } => {
                    let mut head = div()
                        .id(SharedString::from(format!("visual-tag-section-{title}")))
                        .h(px(24.0))
                        .flex_none()
                        .pl(px(8.0))
                        .pr(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_color(p.muted)
                        .child(div().w(px(14.0)).child(if open { "▾" } else { "▸" }))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(gpui::FontWeight::BOLD)
                                .child(SharedString::from(title)),
                        )
                        .when(!open, |d| d.child(SharedString::from(count.to_string())));
                    if folds {
                        head = head
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(Popup::Tags(t)) = this.popup.as_mut() {
                                    t.more_open = !t.more_open;
                                }
                                cx.notify();
                            }));
                    }
                    list = list.child(head);
                }
                Row::Entry(i) => {
                    let lit = i == highlighted;
                    let current = i as i32 == opt.index;
                    let name = opt.name.clone();
                    let select = p.select;
                    list = list.child(
                        div()
                            .id(("visual-tag-entry", i))
                            .h(px(24.0))
                            .flex_none()
                            .mx(px(2.0))
                            .pl(px(6.0))
                            .pr(px(8.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .rounded(px(2.0))
                            .border_1()
                            .border_color(if lit {
                                p.accent
                            } else {
                                gpui::Rgba {
                                    r: 0.0,
                                    g: 0.0,
                                    b: 0.0,
                                    a: 0.0,
                                }
                            })
                            .when(lit, |d| d.bg(select))
                            .hover(move |s| s.bg(select))
                            .child(div().w(px(14.0)).when(current, |d| d.child("✓")))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(SharedString::from(opt.choices[i].clone())),
                            )
                            .child(div().font_family("monospace").text_color(p.muted).child(
                                SharedString::from(opt.notes.get(i).cloned().unwrap_or_default()),
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.popup = None;
                                let name = name.clone();
                                window.defer(cx, move |window, cx| {
                                    Self::set_option(&name, i as i32, window, cx)
                                });
                                cx.notify();
                            })),
                    );
                }
            }
        }
        let this = cx.entity().downgrade();
        gpui::deferred(
            gpui::anchored()
                .position(picker.at)
                .snap_to_window_with_margin(px(4.0))
                .child(
                    div()
                        .id("visual-tag-picker")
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
                        .on_mouse_down_out(move |_, _, cx| {
                            let _ = this.update(cx, |bar, cx| {
                                bar.popup = None;
                                cx.notify();
                            });
                        })
                        .child(
                            div()
                                .m(px(5.0))
                                .h(px(24.0))
                                .px(px(8.0))
                                .flex()
                                .items_center()
                                .rounded(px(ThemeMetrics::RADIUS))
                                .border_1()
                                .border_color(p.accent)
                                .bg(p.field)
                                .child(search_text),
                        )
                        .child(div().h(px(1.0)).bg(p.line))
                        .child(list)
                        .child(div().h(px(1.0)).bg(p.line))
                        .child(edit_tags_row(&p, window, cx)),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }
}

fn edit_tags_row(p: &Palette, window: &Window, cx: &mut Context<VisualSubBar>) -> AnyElement {
    let select = p.select;
    div()
        .id("visual-tag-picker-edit")
        .mt(px(2.0))
        .mb(px(2.0))
        .mx(px(2.0))
        .h(px(24.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(2.0))
        .text_color(p.text)
        .hover(move |s| s.bg(select))
        .a11y_button(translate(cx, "visual-tools-edit-tags-cf44bd47"))
        .child(div().ml(px(4.0)).w(px(16.0)).flex_shrink_0().children(icon(
            "tag-edit",
            16.0,
            p.roles.text(),
            window,
            cx,
        )))
        .child(
            div()
                .flex_1()
                .child(translate(cx, "visual-tools-edit-tags-cf44bd47")),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.popup = None;
            window.defer(cx, |window, cx| {
                VisualSubBar::set_option("edit", 1, window, cx)
            });
            cx.notify();
        }))
        .into_any_element()
}

impl Focusable for VisualSubBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.focus.clone().unwrap_or_else(|| cx.focus_handle())
    }
}

impl Render for VisualSubBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&media, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        self.observe_session(cx);
        let focus = self.ensure_focus(window, cx);
        let p = Palette::of(cx);

        let Some(ctrl) = Self::controller(cx) else {
            return div().id("visual-sub-bar");
        };
        let (family, options, values, enabled, batch_count, target_count) =
            ctrl.update(cx, |c, cx| {
                (
                    c.active_family(),
                    c.options(cx),
                    c.values(cx),
                    c.rail_enabled(cx),
                    c.batch_count(),
                    c.target_count(cx),
                )
            });
        if family != self.family {
            self.family = family;
            self.popup = None;
            self.more = None;
            self.edit = None;
            self.scrub = None;
        }
        let hint = family_hint(family, &options, cx);
        if self.column {
            return self.render_column(
                column::Inputs {
                    family,
                    options,
                    values,
                    enabled,
                    batch_count,
                    target_count,
                    hint,
                },
                &focus,
                window,
                cx,
            );
        }
        let pointer = family == Family::Crosshair;
        let batch_tool = !pointer;
        let segments = if pointer {
            Vec::new()
        } else {
            ordered_segments(&options, &values)
        };
        let shown = !pointer && (!segments.is_empty() || batch_tool);
        if !shown {
            *self.hint.borrow_mut() = SharedString::default();
            return div().id("visual-sub-bar");
        }
        let hydra = family == Family::Hydra;

        if self.widths.len() != segments.len() {
            self.widths = (0..segments.len()).map(|_| cell()).collect();
        }
        let widths: Option<Vec<f32>> = self
            .widths
            .iter()
            .map(|c| {
                let w = f32::from(c.get().size.width);
                (w > 0.0).then_some(w)
            })
            .collect();
        let available = (f32::from(self.area.get().size.width) - 10.0).max(0.0);
        let picker_w = f32::from(self.picker.get().size.width);
        let row_room = available
            - if batch_tool {
                picker_w + ROW_SPACING
            } else {
                0.0
            };
        let guide_w = BUTTON + ROW_SPACING;
        let width_of = |k: usize, w: &[f32]| {
            w[..k].iter().sum::<f32>() + k.saturating_sub(1) as f32 * GROUP_SPACING
        };
        let n = segments.len();
        let measured = available > 0.0 && widths.is_some();
        let guide_in_row = !hint.is_empty()
            && (!measured || width_of(n, widths.as_deref().unwrap_or(&[])) + guide_w <= row_room);
        let groups_room = row_room - if guide_in_row { guide_w } else { 0.0 };
        let fit = match widths.as_deref() {
            Some(w) if measured && width_of(n, w) > groups_room => {
                let mut k = 0;
                while k < n && width_of(k + 1, w) <= groups_room - BUTTON - ROW_SPACING {
                    k += 1;
                }
                k
            }
            _ => n,
        };
        let folded = fit < n;
        *self.hint.borrow_mut() = if !guide_in_row && !folded {
            hint.clone().into()
        } else {
            SharedString::default()
        };
        if !folded {
            self.more = None;
        }

        let entity = cx.entity_id();
        let mut groups = div()
            .id("visual-tool-groups")
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GROUP_SPACING));
        for (i, seg) in segments.iter().enumerate() {
            let el = self
                .render_segment(seg, i, true, false, enabled, window, cx)
                .relative()
                .child(bounds_probe(self.widths[i].clone(), Some(entity)));
            groups = groups.child(if i >= fit { el.invisible() } else { el });
        }

        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ROW_SPACING))
            .size_full()
            .child(groups);

        if guide_in_row {
            let guide_cell = self.anchor("__guide");
            let open = matches!(self.popup, Some(Popup::Guide { .. }));
            let mut b = tool_button("visual-tool-guide", "help", BUTTON, open, true, window, cx)
                .relative()
                .a11y_button(translate(cx, "visual-tools-how-this-tool-works"))
                .child(bounds_probe(guide_cell.clone(), None))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.popup = if matches!(this.popup, Some(Popup::Guide { .. })) {
                        None
                    } else {
                        Some(Popup::Guide {
                            at: below(guide_cell.get()),
                        })
                    };
                    cx.notify();
                }));
            if !open {
                b = b.tooltip(tip_builder(hint.clone()));
            }
            row = row.child(b);
        }
        if folded {
            let more_cell = self.anchor("__more");
            let open = self.more.is_some();
            let more_text = translate(cx, "visual-tools-more-options");
            let mut b = tool_button(
                "visual-tool-more",
                "menu-more",
                BUTTON,
                open,
                true,
                window,
                cx,
            )
            .relative()
            .a11y_button(more_text.clone())
            .child(bounds_probe(more_cell.clone(), None))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.popup = None;
                this.more = match this.more {
                    Some(_) => None,
                    None => {
                        let focus = this.ensure_focus(window, cx);
                        window.focus(&focus, cx);
                        Some(below(more_cell.get()))
                    }
                };
                cx.notify();
            }));
            if !open {
                b = b.tooltip(tip_builder(more_text));
            }
            row = row.child(b);
        }
        if batch_tool {
            let pick_tip = match batch_count {
                0 => translate(cx, "visual-tools-pick-selected-lines-the-tools").to_string(),
                1 => translate(cx, "visual-tools-pick-selected-lines-1-line").to_string(),
                n => translate_count(cx, "visual-tools-pick-selected-lines-lines-picked", n),
            };
            let mut picker = div()
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ROW_SPACING))
                .child(bounds_probe(self.picker.clone(), Some(entity)));
            let mut pick = tool_button(
                "visual-pick-batch",
                "pick-lines",
                BUTTON,
                batch_count > 0,
                enabled,
                window,
                cx,
            )
            .a11y_checkbox(
                translate(cx, "visual-tools-pick-selected-lines"),
                batch_count > 0,
            )
            .tooltip(tip_builder(pick_tip));
            if enabled {
                pick = pick.on_click(|_, _, cx| {
                    if let Some(ctrl) = Self::controller(cx) {
                        ctrl.update(cx, |c, cx| {
                            c.pick_selected(cx);
                        });
                    }
                });
            }
            picker = picker.child(pick);
            if hydra {
                let text = Self::target_text(batch_count, target_count, cx);
                picker = picker.child(div().ml(px(4.0)).text_color(p.text).child(text));
            } else if batch_count > 0 {
                let text = if batch_count == 1 {
                    translate(cx, "visual-tools-1-line").to_string()
                } else {
                    translate_count(cx, "visual-tools-lines-bd39ba7f", batch_count)
                };
                picker = picker.child(div().text_color(p.text).child(text));
            }
            if batch_count > 0 {
                let clear_text = translate(cx, "visual-tools-clear-picked-lines");
                picker = picker.child(
                    tool_button(
                        "visual-clear-batch",
                        "clear",
                        BUTTON,
                        false,
                        true,
                        window,
                        cx,
                    )
                    .a11y_button(clear_text.clone())
                    .tooltip(tip_builder(clear_text))
                    .on_click(|_, _, cx| {
                        if let Some(ctrl) = Self::controller(cx) {
                            ctrl.update(cx, |c, cx| c.clear_picked_lines(cx));
                        }
                    }),
                );
            }
            row = row.child(picker);
        }

        let mut bar = div()
            .id("visual-sub-bar")
            .key_context("VisualToolBar")
            .track_focus(&focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .w_full()
            .h(px(BAR_HEIGHT))
            .flex_shrink_0()
            .pt(px(3.0))
            .pb(px(3.0))
            .pl(px(6.0))
            .pr(px(4.0))
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .child(bounds_probe(self.area.clone(), Some(entity)))
            .child(row);

        bar = bar.child(self.scrub_tracker(cx));

        if let Some(at) = self.more {
            let mut body = div().flex().flex_col().gap(px(6.0)).child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(translate(cx, "visual-tools-more-options")),
                    )
                    .when(!hint.is_empty(), |row| {
                        let more_cell = self.anchors.get("__more").cloned();
                        row.child(
                            tool_button(
                                "visual-tool-more-guide",
                                "help",
                                BUTTON,
                                false,
                                true,
                                window,
                                cx,
                            )
                            .a11y_button(translate(cx, "visual-tools-how-this-tool-works"))
                            .tooltip(tip_builder(hint.clone()))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let at =
                                        more_cell.as_ref().map_or_else(|| at, |c| beside(c.get()));
                                    this.more = None;
                                    this.popup = Some(Popup::Guide { at });
                                    cx.notify();
                                },
                            )),
                        )
                    }),
            );
            for (i, seg) in segments.iter().enumerate().skip(fit) {
                body = body.child(self.render_segment(seg, i, true, true, enabled, window, cx));
            }
            bar = bar.child(popover(at, "visual-tool-more-popover", body, cx));
        }
        match self.popup.clone() {
            Some(Popup::Choice { name, at }) => {
                if let Some(opt) = options.iter().find(|o| o.name == name) {
                    window.focus(&focus, cx);
                    bar = bar.child(self.render_choice_menu(opt, at, window, cx));
                }
            }
            Some(Popup::Tags(picker)) => {
                if let Some(opt) = options.iter().find(|o| o.name == picker.name) {
                    window.focus(&focus, cx);
                    bar = bar.child(self.render_tag_picker(opt, &picker, window, cx));
                }
            }
            Some(Popup::Guide { at }) => {
                let body = render_guide(family, &hint, cx);
                bar = bar.child(popover(at, "visual-tool-guide-popover", body, cx));
            }
            None => {}
        }
        bar
    }
}

fn popover(
    at: Point<Pixels>,
    id: &'static str,
    body: gpui::Div,
    cx: &mut Context<VisualSubBar>,
) -> AnyElement {
    let p = Palette::of(cx);
    let this = cx.entity().downgrade();
    gpui::deferred(
        gpui::anchored()
            .position(at)
            .snap_to_window_with_margin(px(4.0))
            .child(
                div()
                    .id(id)
                    .occlude()
                    .child(hikari_shell::covers_web_views())
                    .p(px(12.0))
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.line)
                    .shadow_md()
                    .text_color(p.text)
                    .text_size(px(13.0))
                    .on_mouse_down_out(move |_, _, cx| {
                        let _ = this.update(cx, |bar, cx| {
                            bar.press_outside_popover();
                            cx.notify();
                        });
                    })
                    .child(body),
            ),
    )
    .with_priority(2)
    .into_any_element()
}
