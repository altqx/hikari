use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, EntityId, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, SharedString, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::controls::{body_text, note_open_popover};
use hikari_shell::{
    ContextMenuSpec, LiteralMenuItem, LocaleDirectionExt as _, MenuItem, VideoFullscreenControl,
    VideoFullscreenRequest, WorkspaceHandle, context_menu_for, media_session_in, type_role_size,
};
use hikari_subtitle::LineId;
use hikari_theme::{ThemeMetrics, TypeRole, UiFont};
use hikari_visual_tools::{Family, ToolOption, ToolOptionKind, ToolValue, ValueEdit};

use crate::controller::VisualToolsController;
use crate::guide::render_guide;
use crate::host::session_entity;
use crate::rail::{SharedHint, observe_visual_sources};
use crate::value_fields::{HasValueFields, ShownValue, ValueFields, value_field, value_field_room};
use crate::views::{
    entry_text, family_hint, group_label_text, option_tooltip_text, translate, translate_count,
};
use crate::widgets::{
    BoundsCell, MenuButton, Palette, below, beside, bounds_probe, chevron, click_menu_button, icon,
    separator, tip_builder, tool_button, widest_label,
};
use crate::window_tools::tools_of;

mod column;
mod tag_picker;

use tag_picker::{TagPicked, TagPicker};

const GROUP_SPACING: f32 = 6.0;
const ITEM_SPACING: f32 = 3.0;
const ROW_SPACING: f32 = 4.0;
const BUTTON: f32 = 24.0;
pub(crate) const BAR_HEIGHT: f32 = 32.0;

#[derive(Clone)]
enum Item {
    Opt(ToolOption),
    Val { value: ToolValue, mark_room: bool },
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
        Item::Val { value, .. } => &value.group,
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
    let mark_room = values.iter().any(|value| value.marked);
    let values = values.iter().cloned();
    let mut vals = group_runs(
        values.map(|value| Item::Val { value, mark_room }).collect(),
        item_group,
    );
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

fn has_edit_row(option: &ToolOption) -> bool {
    option.list_ends && option.choices.len() > 1
}

/// A line stands above the row that edits the list.
fn choice_of_row(option: &ToolOption, row: usize) -> i32 {
    let below_line = has_edit_row(option) && row >= option.choices.len();
    i32::try_from(row - usize::from(below_line)).unwrap_or(-1)
}

fn choice_rows(option: &ToolOption, cx: &App) -> Vec<MenuItem> {
    let last = option.choices.len().saturating_sub(1);
    let mut rows = Vec::with_capacity(option.choices.len() + 1);
    for (index, choice) in option.choices.iter().enumerate() {
        let edits = has_edit_row(option) && index == last;
        let text = match (option.list_ends, index) {
            (true, 0) => translate(cx, "visual-tools-free-drawing"),
            (true, _) if edits => translate(cx, "visual-tools-edit-shapes-ecfb0fcf"),
            (true, _) => choice.clone().into(),
            (false, _) => entry_text(choice, cx).into(),
        };
        let row = LiteralMenuItem::new("", text)
            .args(index.into())
            .enabled(true)
            .closes_menu();
        if edits {
            rows.push(MenuItem::Separator);
            rows.push(row.icon("edit").into());
            continue;
        }
        let row = row.checked(i32::try_from(index) == Ok(option.index));
        let combines = [
            "shape-unite",
            "shape-subtract",
            "shape-intersect",
            "shape-exclude",
        ];
        let role = option
            .choice_roles
            .get(index)
            .filter(|role| combines.contains(&role.as_str()));
        rows.push(match role {
            Some(role) => row.icon(role.clone()).into(),
            None => row.into(),
        });
    }
    rows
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
    Tags {
        name: String,
        at: Point<Pixels>,
        picker: Entity<TagPicker>,
    },
    Guide {
        at: Point<Pixels>,
    },
}

/// The option whose choices the window's shared menu shows.
struct OpenChoice {
    name: String,
    previewed: i32,
    _watch: Subscription,
}

struct Scrub {
    name: String,
    last_x: f32,
    current: f64,
    step: f64,
    active: bool,
    sent: String,
}

#[derive(Default, PartialEq, Eq)]
struct EditTarget {
    document: Option<EntityId>,
    line: Option<LineId>,
    batch: usize,
}

/// Option and value row for the active visual tool, drawn above the Video transport the way
/// qt-final `VisualToolBar` lays it out: grouped segments folding into "More options", the
/// guide button, and the batch picker.
pub struct VisualSubBar {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
    session: Option<(EntityId, Subscription)>,
    focus: Option<FocusHandle>,
    area: BoundsCell,
    picker: BoundsCell,
    widths: Vec<BoundsCell>,
    anchors: HashMap<String, BoundsCell>,
    popup: Option<Popup>,
    choice: Option<OpenChoice>,
    choice_menu: MenuButton,
    more: Option<Point<Pixels>>,
    fields: ValueFields,
    edit_target: EditTarget,
    scrub: Option<Scrub>,
    hint: SharedHint,
    family: Family,
    column: bool,
}

fn cell() -> BoundsCell {
    Rc::new(Cell::new(Bounds::default()))
}

impl VisualSubBar {
    pub fn new(tools: Entity<VisualToolsController>) -> Self {
        Self::with_hint(tools, SharedHint::default())
    }

    pub(crate) fn with_hint(tools: Entity<VisualToolsController>, hint: SharedHint) -> Self {
        Self {
            tools,
            subs: None,
            session: None,
            focus: None,
            area: cell(),
            picker: cell(),
            widths: Vec::new(),
            anchors: HashMap::new(),
            popup: None,
            choice: None,
            choice_menu: MenuButton::default(),
            more: None,
            fields: ValueFields::default(),
            edit_target: EditTarget::default(),
            scrub: None,
            hint,
            family: Family::Crosshair,
            column: false,
        }
    }

    pub(crate) fn inspector(tools: Entity<VisualToolsController>) -> Self {
        Self {
            column: true,
            ..Self::new(tools)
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

    fn observe_session(&mut self, cx: &mut Context<Self>) {
        let current = session_entity(self.tools.read(cx).shell(), cx);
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

    pub(crate) fn ensure_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        self.focus.get_or_insert_with(|| cx.focus_handle()).clone()
    }

    fn drop_edits_of_other_lines(&mut self, batch: usize, cx: &App) {
        let session = session_entity(self.tools.read(cx).shell(), cx);
        let target = EditTarget {
            document: session.as_ref().map(Entity::entity_id),
            line: session.and_then(|session| session.read(cx).selection().active),
            batch,
        };
        if target != self.edit_target {
            self.edit_target = target;
            self.fields.drop_edits();
        }
    }

    fn set_option(name: &str, value: i32, window: &mut Window, cx: &mut App) {
        if let Some(ctrl) = tools_of(window, cx) {
            ctrl.update(cx, |c, cx| {
                c.set_option_in(name, value, Some(window), cx);
            });
        }
    }

    fn set_value(&self, name: &str, text: &str, edit: ValueEdit, cx: &mut App) -> bool {
        self.tools
            .update(cx, |tools, cx| tools.set_value(name, text, edit, cx))
    }

    fn mark_value(&self, name: &str, cx: &mut App) {
        self.tools.update(cx, |tools, cx| {
            tools.mark_value(name, cx);
        });
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        self.popup = None;
        cx.notify();
    }

    fn press_outside_popover(&mut self, at: Point<Pixels>) {
        let list_open = self.choice.is_some() || matches!(self.popup, Some(Popup::Tags { .. }));
        let opener = match (&self.more, self.column) {
            (Some(_), _) => "__more",
            (None, true) => "__inspector_guide",
            (None, false) => "__guide",
        };
        let on_opener = (self.anchors.get(opener)).is_some_and(|button| button.get().contains(&at));
        if !list_open && !on_opener {
            self.popup = None;
            self.more = None;
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.choice.is_some() {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => match self.popup {
                Some(Popup::Guide { .. }) => self.close_popup(cx),
                None if self.more.take().is_some() => cx.notify(),
                _ => {}
            },
            "enter" if self.popup.is_none() && self.more.take().is_some() => {
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn scrub_move(&mut self, x: f32, shift: bool, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub.as_mut() else {
            return;
        };
        let dx = x - scrub.last_x;
        if !scrub.active && dx.abs() < 3.0 {
            return;
        }
        let whole_dx = dx.round();
        scrub.last_x += whole_dx;
        scrub.active = true;
        let step = scrub.step * if shift { 0.1 } else { 1.0 };
        let next = scrub.current + f64::from(whole_dx) * step;
        let text = format_number(next);
        if text == scrub.sent {
            return;
        }
        let name = scrub.name.clone();
        if !self.set_value(&name, &text, ValueEdit::Sample, cx) {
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
            self.set_value(&scrub.name, &scrub.sent, ValueEdit::Commit, cx);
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
                let mut row = div()
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .h(px(BUTTON));
                for (ix, choice) in opt.choices.iter().enumerate() {
                    let chosen = ix as i32 == opt.index;
                    let text = entry_text(choice, cx);
                    let mut seg = div()
                        .id(SharedString::from(format!("{id_base}-{ix}")))
                        .h(px(BUTTON))
                        .px(px(10.0))
                        .when(ix > 0, |d| d.ms_for(p.dir, px(-1.0)))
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
            && (self.shows_choices_of(&opt.name)
                || matches!(&self.popup, Some(Popup::Tags { name, .. }) if *name == opt.name));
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
                .flex_row_for(p.dir)
                .items_center()
                .gap(px(6.0))
                .ps_for(p.dir, px(6.0))
                .pe_for(p.dir, px(20.0))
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
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                        .text_size(
                            UiFont::current(cx)
                                .role_size(TypeRole::pixel_factor(0.92, gpui::FontWeight::NORMAL)),
                        )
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
                } else if opt.list_ends {
                    opt.choices[i].clone()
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
                .flex_row_for(p.dir)
                .items_center()
                .gap(px(8.0))
                .ps_for(p.dir, px(8.0))
                .pe_for(p.dir, px(6.0))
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
            let pressed = opt.name.clone();
            button = button.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    if this.shows_choices_of(&pressed) {
                        this.choice_menu.press();
                    }
                }),
            );
            button = button.on_click(cx.listener(move |this, _, window, cx| {
                if this.popup.is_some() {
                    this.close_popup(cx);
                    return;
                }
                if searchable {
                    this.open_tag_picker(&name, &anchor, window, cx);
                } else {
                    this.click_choices(&name, anchor.get(), window, cx);
                }
                cx.notify();
            }));
        }
        button.into_any_element()
    }

    fn render_value(
        &mut self,
        val: &ToolValue,
        mark_room: bool,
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
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(ITEM_SPACING))
            .flex_shrink_0();
        if val.swatch != 0 {
            row = row.child(
                div()
                    .w(px(22.0))
                    .h(px(22.0))
                    .ms_for(p.dir.flipped(), px(3.0))
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(p.control)
                    .bg(crate::paint::argb_to_rgba(val.swatch | 0xff00_0000)),
            );
        }
        if val.editable && mark_room {
            row = row.child(
                div()
                    .text_size(px(9.0))
                    .text_color(p.accent)
                    .when(!val.marked, |mark| mark.invisible())
                    .child("◆"),
            );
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
                        this.mark_value(&name, cx);
                        this.fields.drop_edit(&name);
                        this.fields.focus(&name, window, cx);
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
            let scrubbed = self
                .scrub
                .as_ref()
                .filter(|scrub| scrubbing && !scrub.sent.is_empty())
                .map(|scrub| scrub.sent.clone());
            let text = scrubbed.as_deref().unwrap_or(&val.text);
            let value = ShownValue {
                name: &val.name,
                text,
                label,
                unit: &val.unit,
                enabled: enabled_tools,
                width: None,
            };
            let field = if live {
                value_field(self, value, window, cx)
            } else {
                value_field_room(&value, window, cx)
            };
            row = row.child(field);
        } else {
            row = row.child(
                div()
                    .min_w(px(44.0))
                    .ms_for(p.dir.flipped(), px(4.0))
                    .flex()
                    .flex_row_for(p.dir)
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
            .flex_row_for(p.dir)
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
                    .ms_for(p.dir.flipped(), px(3.0))
                    .text_size(type_role_size(12.0, cx))
                    .text_color(p.muted)
                    .child(SharedString::from(group_label_text(&seg.group, cx))),
            );
        }
        for item in &seg.items {
            row = row.child(match item {
                Item::Opt(o) => self.render_option(o, live, enabled, window, cx),
                Item::Val { value, mark_room } => {
                    self.render_value(value, *mark_room, live, enabled, window, cx)
                }
            });
        }
        row
    }

    fn shows_choices_of(&self, name: &str) -> bool {
        self.choice.as_ref().is_some_and(|open| open.name == name)
    }

    fn click_choices(
        &mut self,
        name: &str,
        button: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.tools.update(cx, |tools, cx| tools.options(cx));
        let Some(option) = options.into_iter().find(|option| option.name == name) else {
            return;
        };
        let Some(menu) = context_menu_for(window.window_handle().window_id(), cx) else {
            return;
        };
        let picked = name.to_owned();
        let spec = ContextMenuSpec::new(button.origin, choice_rows(&option, cx))
            .below(button)
            .on_activate(move |_, choice, window, cx| {
                if let Some(choice) = choice
                    .as_i64()
                    .and_then(|choice| i32::try_from(choice).ok())
                {
                    Self::set_option(&picked, choice, window, cx);
                }
                true
            });
        click_menu_button(self, |bar| &mut bar.choice_menu, spec, window, cx);
        if !self.choice_menu.is_open() {
            return;
        }
        self.choice = Some(OpenChoice {
            name: name.to_owned(),
            previewed: -1,
            _watch: cx.observe(&menu, move |bar, menu, cx| {
                let menu = menu.read(cx);
                let choice = menu
                    .highlighted_item()
                    .map(|row| choice_of_row(&option, row));
                bar.preview_choice(choice.unwrap_or(-1), menu.is_open(), cx);
            }),
        });
    }

    fn preview_choice(&mut self, choice: i32, menu_open: bool, cx: &mut Context<Self>) {
        let Some(open) = self.choice.as_mut() else {
            return;
        };
        if open.previewed != choice {
            open.previewed = choice;
            self.tools.update(cx, |tools, cx| {
                tools.preview_option(&open.name, choice, cx);
            });
        }
        if !menu_open {
            self.choice = None;
            cx.notify();
        }
    }

    fn open_tag_picker(
        &mut self,
        name: &str,
        button: &BoundsCell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = self.tools.update(cx, |tools, cx| tools.options(cx));
        let Some(tags) = options.into_iter().find(|option| option.name == name) else {
            return;
        };
        let picker = cx.new(|cx| TagPicker::new(tags, button.clone(), window, cx));
        cx.subscribe_in(&picker, window, |this, _, picked, window, cx| {
            this.tag_picked(picked, window, cx);
        })
        .detach();
        self.popup = Some(Popup::Tags {
            name: name.to_owned(),
            at: below(button.get()),
            picker,
        });
    }

    fn tag_picked(&mut self, picked: &TagPicked, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Popup::Tags { name, .. }) = self.popup.take() else {
            return;
        };
        if let Some(focus) = &self.focus {
            window.focus(focus, cx);
        }
        let change = match picked {
            TagPicked::Tag(index) => i32::try_from(*index).ok().map(|index| (name, index)),
            TagPicked::EditTags => Some(("edit".to_owned(), 1)),
            TagPicked::Nothing => None,
        };
        if let Some((option, value)) = change {
            window.defer(cx, move |window, cx| {
                Self::set_option(&option, value, window, cx)
            });
        }
        cx.notify();
    }
}

fn tag_popup(
    at: Point<Pixels>,
    picker: Entity<TagPicker>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    note_open_popover("visual-tag-popover", window, cx);
    gpui::deferred(
        gpui::anchored()
            .position(at)
            .snap_to_window_with_margin(px(4.0))
            .child(picker),
    )
    .with_priority(2)
    .into_any_element()
}

impl HasValueFields for VisualSubBar {
    fn value_fields(&mut self) -> &mut ValueFields {
        &mut self.fields
    }

    fn value_focused(&mut self, name: &str, cx: &mut Context<Self>) {
        self.mark_value(name, cx);
    }

    fn value_entered(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        self.more = None;
        self.set_value(name, text, ValueEdit::Commit, cx);
    }

    fn escape_without_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.scrub = None;
        if self.tools.update(cx, |tools, cx| tools.escape(cx)) {
            return true;
        }
        if self.column {
            VideoFullscreenControl::request(VideoFullscreenRequest::FocusPicture, Some(window), cx);
        }
        self.column
    }
}

impl Focusable for VisualSubBar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.focus.clone().unwrap_or_else(|| cx.focus_handle())
    }
}

impl Render for VisualSubBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(&self.tools, cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            if let Some(media) = media_session_in(self.tools.read(cx).shell(), cx) {
                subs.push(cx.observe(&media, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        self.observe_session(cx);
        let focus = self.ensure_focus(cx);
        let p = Palette::of(cx);

        let (family, options, values, enabled, batch_count, target_count) =
            self.tools.update(cx, |c, cx| {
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
            self.choice = None;
            self.more = None;
            self.scrub = None;
            self.fields.drop_edits();
        }
        self.drop_edits_of_other_lines(batch_count, cx);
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
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(GROUP_SPACING));
        for (i, seg) in segments.iter().enumerate() {
            let el = self
                .render_segment(seg, i, i < fit, false, enabled, window, cx)
                .relative()
                .child(bounds_probe(self.widths[i].clone(), Some(entity)));
            groups = groups.child(if i >= fit { el.invisible() } else { el });
        }

        let mut row = div()
            .flex()
            .flex_row_for(p.dir)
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
                        let focus = this.ensure_focus(cx);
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
                .flex_row_for(p.dir)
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
            if batch_count > 0 {
                pick = pick.aria_description(match batch_count {
                    1 => translate(cx, "visual-tools-1-line-picked").to_string(),
                    n => translate_count(cx, "visual-tools-lines-picked", n),
                });
            }
            if enabled {
                pick = pick.on_click(cx.listener(|this, _, _, cx| {
                    this.tools.update(cx, |tools, cx| {
                        tools.pick_selected(cx);
                    });
                }));
            }
            picker = picker.child(pick);
            if hydra {
                let text = Self::target_text(batch_count, target_count, cx);
                picker = picker.child(div().ms_for(p.dir, px(4.0)).text_color(p.text).child(text));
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tools
                            .update(cx, |tools, cx| tools.clear_picked_lines(cx));
                    })),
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
            .ps_for(p.dir, px(6.0))
            .pe_for(p.dir, px(4.0))
            .bg(p.panel)
            .text_color(p.text)
            .text_size(body_text(cx))
            .child(bounds_probe(self.area.clone(), Some(entity)))
            .child(row);

        bar = bar.child(self.scrub_tracker(cx));

        if let Some(at) = self.more {
            let mut body = div().flex().flex_col().gap(px(6.0)).child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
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
            bar = bar.child(popover(at, "visual-tool-more-popover", body, window, cx));
        }
        match self.popup.clone() {
            Some(Popup::Tags { at, picker, .. }) => {
                bar = bar.child(tag_popup(at, picker, window, cx))
            }
            Some(Popup::Guide { at }) => {
                let body = render_guide(family, cx);
                bar = bar.child(popover(at, "visual-tool-guide-popover", body, window, cx));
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
    window: &mut Window,
    cx: &mut Context<VisualSubBar>,
) -> AnyElement {
    note_open_popover(id, window, cx);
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
                    .text_align_for(p.dir)
                    .text_color(p.text)
                    .text_size(body_text(cx))
                    .on_mouse_down_out(move |event, _, cx| {
                        let _ = this.update(cx, |bar, cx| {
                            bar.press_outside_popover(event.position);
                            cx.notify();
                        });
                    })
                    .child(body),
            ),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_highlighted_row_previews_the_choice_it_runs(cx: &mut gpui::TestAppContext) {
        let shapes = |list_ends| ToolOption {
            choices: ["", "Star", "Heart", ""].map(str::to_owned).to_vec(),
            list_ends,
            ..ToolOption::default()
        };
        for option in [shapes(false), shapes(true)] {
            let rows = cx.update(|cx| choice_rows(&option, cx));
            let mut run = Vec::new();
            for (row, item) in rows.iter().enumerate() {
                if let MenuItem::Literal(item) = item {
                    assert_eq!(item.args, choice_of_row(&option, row));
                    run.push(choice_of_row(&option, row));
                }
            }
            assert_eq!(run, [0, 1, 2, 3]);
        }
    }
}
