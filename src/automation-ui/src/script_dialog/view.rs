use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, Context, DispatchPhase, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    ScrollHandle, SharedString, StyledText, Subscription, Task, UnderlineStyle, Window, WindowId,
    canvas, div, point, prelude::*, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{
    Enter, IndentInline, InputEvent, InputState, OutdentInline, Textarea, TextareaState,
};
use hikari_dock::focused_panel_bounds_in;
use hikari_editor_core::TagColour;
use hikari_lua_protocol::{DialogResult, DialogValueType, dialog_value_type};
use hikari_settings::{
    ClashAction as TierClash, ClashChoice, Tier, WindowId as SettingsWindow, other_tier,
};
use hikari_shell::controls::{
    BODY_TEXT, Button, CheckBox, ControlColours, FieldLook, Popover, ScrollBar, ScrollBarStyle,
    TextField, TierSaveButton, button_height, field_frame, focus_as_tab, icon_element,
    mark_focused_as_tab, rgba, tab_focused, with_tooltip,
};
use hikari_shell::menu_popup::MENU_ROW_HEIGHT;
use hikari_shell::{
    ClashAction, ClashReviewSpec, ClashRow, ColourPickerOptions, ColourPopover, ColourPopoverEvent,
    ContextMenuSpec, DialogContent, DialogHost, DialogWindowHandle, DialogWindowSpec, I18nEntity,
    LayoutDirection, LiteralMenuItem, LocaleChanged, LocaleDirectionExt as _, MenuItem,
    MessageBoxEvent, MessageBoxSpec, MessageBoxView, MessageChoice, MessageChoiceRole,
    NoticeSeverity, SettingsHandle, context_menu_for, open_clash_review, open_dialog_window,
    parse_mnemonic, shell_window_of, show_context_menu,
};
use hikari_theme::UiFont;
use serde_json::json;

use crate::colour::ScriptColour;

use super::dropdown::{Picked, ScriptDropdown};
use super::grid::{CellRects, FormGrid, placements};
use super::model::{
    ControlState, MnemonicTarget, ScriptDialogController, is_colour_kind, is_numeric_kind, tr, tr_1,
};

const MARKER_ROOM: f32 = 6.0;
const SCROLL_ROOM: f32 = 10.0;
const SECTION_GAP: f32 = 12.0;
const STEPPER_WIDTH: f32 = 18.0;
const SWATCH_BUTTON_WIDTH: f32 = 40.0;
const CONTENT_TOP: f32 = 12.0;
const STEP_ICON: f32 = 12.0;
const HINT_LINES: f32 = 3.0;
const HOLD_DELAY: Duration = Duration::from_millis(800);
const HOLD_REPEAT: Duration = Duration::from_millis(60);
const WHEEL_UNITS_PER_LINE: f32 = 40.0;
const WHEEL_UNITS_PER_PIXEL: f32 = 8.0;

const LAST_USED: &str = "dialogLastUsed";
const PRESET: &str = "dialogPreset";
const SAVE_PRESET: &str = "dialogSavePreset";
const SEND_PRESET: &str = "dialogSendPreset";
const DELETE_PRESET: &str = "dialogDeletePreset";
const RESET: &str = "dialogReset";

#[derive(Debug, Clone, PartialEq)]
pub enum ScriptDialogViewEvent {
    Finished(DialogResult),
}

enum Widget {
    Label,
    Field(FocusSlot<InputState>),
    Area(FocusSlot<TextareaState>),
    Check(FocusHandle),
    List(Entity<ScriptDropdown>),
    Colour {
        swatch: FocusHandle,
        text: FocusSlot<InputState>,
    },
}

/// A text state, made in the dialog's own window because it listens for that window's focus.
type FocusSlot<T> = Option<Entity<T>>;

struct SavePopover {
    name: Entity<InputState>,
    return_focus: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

/// The control the colour popover edits, and its colour from before.
#[derive(Clone, Copy)]
struct Colouring {
    index: usize,
    before: ScriptColour,
}

struct Drag {
    index: usize,
    at: Point<Pixels>,
}

/// Parts that belong to the dialog's own window and so don't exist while its opener measures it.
struct OwnWindow {
    question: Entity<MessageBoxView>,
    dialogs: Entity<DialogHost>,
    colours: Option<Entity<ColourPopover>>,
    _subscriptions: Vec<Subscription>,
}

/// qt-final's `AutomationDialog`: a script's `aegisub.dialog.display` window.
pub struct ScriptDialogView {
    controller: ScriptDialogController,
    i18n: Entity<I18nEntity>,
    focus: FocusHandle,
    widgets: Vec<Widget>,
    buttons: Vec<FocusHandle>,
    more: Rc<Cell<Option<Bounds<Pixels>>>>,
    menu_changes: Option<Subscription>,
    swatches: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    colouring: Option<Colouring>,
    opener: Option<WindowId>,
    embedded: bool,
    handle: Option<DialogWindowHandle>,
    own: Option<OwnWindow>,
    save: Option<SavePopover>,
    deleting: Option<(String, Tier)>,
    alt_held: bool,
    hovered: Option<usize>,
    focused: Option<usize>,
    scroll: ScrollHandle,
    rects: CellRects,
    drag: Option<Drag>,
    hold: Option<Task<()>>,
    _i18n_sub: Subscription,
}

impl EventEmitter<ScriptDialogViewEvent> for ScriptDialogView {}

impl Focusable for ScriptDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// An open script dialog.
#[derive(Clone)]
pub struct ScriptDialogHandle {
    pub view: Entity<ScriptDialogView>,
    window: DialogWindowHandle,
}

impl ScriptDialogHandle {
    /// Closes the dialog with the answer of a closed one, which isn't remembered.
    pub fn cancel(&self, cx: &mut App) {
        self.view.update(cx, |view, _| view.controller.finish(-1));
        self.window.reject(cx);
    }

    pub fn raise(&self, cx: &mut App) {
        self.window.raise(cx);
    }

    /// Closes the dialog without answering its script.
    pub fn withdraw(&self, cx: &mut App) {
        self.view.update(cx, |view, _| view.controller.withdraw());
        self.window.reject(cx);
    }
}

/// Opens `controller`'s dialog over the active window, or a window of `shell` when the active one
/// isn't. The window stays usable. Without a window that can show dialogs the
/// script gets the answer of a closed one.
pub fn open_script_dialog(
    controller: ScriptDialogController,
    shell: Option<SettingsWindow>,
    i18n: Entity<I18nEntity>,
    cx: &mut App,
) -> Option<ScriptDialogHandle> {
    let view = cx.new(|cx| ScriptDialogView::new(controller, i18n, cx));
    let spec = view.read(cx).window_spec(view.downgrade());
    let mut windows: Vec<_> = cx.active_window().into_iter().chain(cx.windows()).collect();
    if shell.is_some() {
        windows.sort_by_key(|window| shell_window_of(window.window_id(), cx) != shell);
    }
    let window = windows.into_iter().find_map(|candidate| {
        candidate
            .update(cx, |_, window, cx| {
                let mut spec = spec.clone();
                spec.beside =
                    focused_panel_bounds_in(window, cx).map(|panel| panel + window.bounds().origin);
                let opened = open_dialog_window(window, cx, view.clone(), spec)?;
                let opener = window.window_handle().window_id();
                view.update(cx, |view, _| {
                    view.opener = Some(opener);
                    view.handle = Some(opened.clone());
                });
                Some(opened)
            })
            .ok()
            .flatten()
    });
    match window {
        Some(window) => Some(ScriptDialogHandle { view, window }),
        None => {
            view.update(cx, |view, _| view.controller.finish(-1));
            None
        }
    }
}

/// `label` without its mnemonic markers, underlining the letter while Alt is held.
fn mnemonic_text(label: &str, underlined: bool) -> StyledText {
    let parsed = parse_mnemonic(label);
    let marks: Vec<(Range<usize>, HighlightStyle)> = parsed
        .mnemonic_range
        .filter(|_| underlined)
        .map(|range| {
            let style = HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    ..Default::default()
                }),
                ..Default::default()
            };
            (range, style)
        })
        .into_iter()
        .collect();
    StyledText::new(parsed.text.into_owned()).with_highlights(marks)
}

/// An invisible line that gives a control the width of its text and takes no height.
fn text_width(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .h_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .invisible()
        .child(text.into())
}

fn picked_colour(colour: TagColour) -> ScriptColour {
    ScriptColour::from_rgb_ass_transparency(colour.r, colour.g, colour.b, colour.a)
}

fn wheel_units(event: &ScrollEvent) -> f32 {
    match event.delta {
        ScrollDelta::Lines(lines) => lines.y * WHEEL_UNITS_PER_LINE,
        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) * WHEEL_UNITS_PER_PIXEL,
    }
}

fn tier_id(tier: Tier) -> &'static str {
    match tier {
        Tier::Project => "project",
        Tier::Mine => "mine",
    }
}

fn tier_word(tier: Tier) -> String {
    tr(match tier {
        Tier::Project => "automation-project",
        Tier::Mine => "automation-yours",
    })
}

fn args_of(name: &str, tier: Tier, move_item: bool) -> serde_json::Value {
    json!({ "name": name, "tier": tier_id(tier), "move": move_item })
}

impl ScriptDialogView {
    fn new(
        mut controller: ScriptDialogController,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        controller.set_i18n_runtime(i18n.read(cx).runtime());
        let dir = i18n.read(cx).direction();
        let i18n_sub = cx.subscribe(&i18n, |this, i18n, _: &LocaleChanged, cx| {
            this.controller.set_i18n_runtime(i18n.read(cx).runtime());
            cx.notify();
        });
        cx.on_release(|this, _| {
            this.controller.finish(-1);
        })
        .detach();
        let widgets = (0..controller.controls().len())
            .map(|index| {
                let spec = &controller.controls()[index].spec;
                match spec.kind.as_str() {
                    "label" => Widget::Label,
                    "textbox" => Widget::Area(None),
                    "checkbox" => Widget::Check(cx.focus_handle().tab_stop(true)),
                    "dropdown" => {
                        let name = controller.name_for(index);
                        let control = &controller.controls()[index];
                        let list = cx.new(|cx| {
                            let mut list = ScriptDropdown::new(&spec.items, name, dir, cx);
                            list.show(control.selected, &control.text, cx);
                            list
                        });
                        cx.subscribe(&list, move |this, _, Picked(item), cx| {
                            if let Some(control) = this.controller.control_mut(index) {
                                control.select(*item);
                            }
                            cx.notify();
                        })
                        .detach();
                        Widget::List(list)
                    }
                    kind if is_colour_kind(kind) => Widget::Colour {
                        swatch: cx.focus_handle().tab_stop(true),
                        text: None,
                    },
                    _ => Widget::Field(None),
                }
            })
            .collect();
        let buttons = controller
            .buttons()
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        Self {
            controller,
            i18n,
            focus: cx.focus_handle(),
            widgets,
            buttons,
            more: Rc::default(),
            menu_changes: None,
            swatches: Rc::default(),
            colouring: None,
            opener: None,
            embedded: false,
            handle: None,
            own: None,
            save: None,
            deleting: None,
            alt_held: false,
            hovered: None,
            focused: None,
            scroll: ScrollHandle::new(),
            rects: CellRects::default(),
            drag: None,
            hold: None,
            _i18n_sub: i18n_sub,
        }
    }

    /// Only the controls, to show inside another window.
    pub(crate) fn embedded(
        controller: ScriptDialogController,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            embedded: true,
            ..Self::new(controller, i18n, cx)
        }
    }

    pub(crate) fn controller(&self) -> &ScriptDialogController {
        &self.controller
    }

    fn window_spec(&self, this: gpui::WeakEntity<Self>) -> DialogWindowSpec {
        let mut spec = DialogWindowSpec::new(
            self.controller.dialog_id(),
            self.controller.title().to_owned(),
        );
        spec.guide_id = Some("automation".to_owned());
        spec.resizable = true;
        spec.default_button = self.buttons.get(self.controller.enter_button()).cloned();
        let enter = this.clone();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            enter.update(cx, |view, cx| view.press_enter(cx)).ok();
        }));
        spec.on_reject = Some(Rc::new(move |_, cx| {
            this.update(cx, |view, cx| view.answer(-1, cx)).ok();
        }));
        spec
    }

    fn answer(&mut self, pressed: i32, cx: &mut Context<Self>) {
        if let Some(result) = self.controller.finish(pressed) {
            cx.emit(ScriptDialogViewEvent::Finished(result));
        }
    }

    fn press(&mut self, index: usize, cx: &mut Context<Self>) {
        self.answer(index as i32, cx);
        if let Some(handle) = &self.handle {
            handle.accept(cx);
        }
    }

    fn press_enter(&mut self, cx: &mut Context<Self>) {
        self.press(self.controller.enter_button(), cx);
    }

    fn dir(&self, cx: &App) -> LayoutDirection {
        self.i18n.read(cx).direction()
    }

    fn change(
        &mut self,
        index: usize,
        change: impl FnOnce(&mut ControlState),
        cx: &mut Context<Self>,
    ) {
        if let Some(control) = self.controller.control_mut(index) {
            change(control);
            cx.notify();
        }
    }

    fn enter_own_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for index in 0..self.widgets.len() {
            let control = &self.controller.controls()[index];
            let text = SharedString::from(control.text.clone());
            if matches!(self.widgets[index], Widget::Area(_)) {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .soft_wrap(false)
                        .default_value(text)
                });
                cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = state.read(cx).value().to_string();
                        this.change(index, |control| control.set_live_text(text), cx);
                    }
                })
                .detach();
                self.widgets[index] = Widget::Area(Some(state));
                continue;
            }
            let (Widget::Field(slot) | Widget::Colour { text: slot, .. }) =
                &mut self.widgets[index]
            else {
                continue;
            };
            let placeholder = control.placeholder_text();
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            });
            *slot = Some(state.clone());
            cx.subscribe(
                &state,
                move |this, state, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        this.change(index, |control| control.set_live_text(text), cx);
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        this.change(index, ControlState::commit, cx);
                    }
                    InputEvent::Focus => {}
                },
            )
            .detach();
        }

        let i18n = self.i18n.clone();
        let question = cx.new(|cx| MessageBoxView::new(i18n.clone(), cx));
        let dialogs = cx.new(|_| DialogHost::new(i18n.clone()));
        let settings = cx.try_global::<SettingsHandle>().map(|s| s.0.clone());
        let colours = settings.map(|settings| {
            cx.new(|cx| ColourPopover::installed(i18n, settings, SettingsWindow::YOURS, cx))
        });
        if let Some(colours) = &colours {
            cx.subscribe_in(colours, window, Self::on_colour).detach();
        }
        let this = cx.entity().downgrade();
        let id = window.window_handle().window_id();
        let mut subscriptions = vec![
            cx.subscribe(&question, |this, _, event: &MessageBoxEvent, cx| {
                let MessageBoxEvent::Finished(outcome) = event;
                if let Some((name, tier)) = this.deleting.take()
                    && outcome.choice_id == "delete"
                    && this.controller.is_open()
                {
                    this.controller.delete_preset(&name, tier, cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && this.alt_held {
                    this.alt_held = false;
                    cx.notify();
                }
            }),
        ];
        if !self.embedded {
            subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
                let modifiers = event.keystroke.modifiers;
                let mut letters = event.keystroke.key.chars();
                let (Some(letter), None) = (letters.next(), letters.next()) else {
                    return;
                };
                if window.window_handle().window_id() != id
                    || !modifiers.alt
                    || modifiers.control
                    || modifiers.shift
                    || modifiers.platform
                {
                    return;
                }
                let handled = this.update(cx, |view, cx| view.alt_letter(letter, window, cx));
                if handled.unwrap_or(false) {
                    cx.stop_propagation();
                }
            }));
        }
        self.own = Some(OwnWindow {
            question,
            dialogs,
            colours,
            _subscriptions: subscriptions,
        });
    }

    fn alt_letter(&mut self, letter: char, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(target) = self.controller.mnemonic_target(letter) else {
            return false;
        };
        match target {
            MnemonicTarget::Press(index) => self.press(index, cx),
            MnemonicTarget::Focus(index) => self.focus_control(index, window, cx),
            MnemonicTarget::Toggle(index) => {
                self.focus_control(index, window, cx);
                self.change(index, |control| control.checked = !control.checked, cx);
            }
        }
        true
    }

    fn focus_handles(&self, index: usize, cx: &App) -> Vec<FocusHandle> {
        match &self.widgets[index] {
            Widget::Label => Vec::new(),
            Widget::Field(state) => state.iter().map(|s| s.read(cx).focus_handle(cx)).collect(),
            Widget::Area(state) => state.iter().map(|s| s.read(cx).focus_handle(cx)).collect(),
            Widget::Check(focus) => vec![focus.clone()],
            Widget::List(list) => vec![list.read(cx).focus_handle(cx)],
            Widget::Colour { swatch, text } => std::iter::once(swatch.clone())
                .chain(text.iter().map(|s| s.read(cx).focus_handle(cx)))
                .collect(),
        }
    }

    fn focus_control(&self, index: usize, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.focus_handles(index, cx).first() {
            focus_as_tab(focus, window, cx);
        }
    }

    /// Follows the keyboard focus for the hint strip and keeps the focused control in view.
    fn track_focus(&mut self, window: &Window, cx: &App) -> Option<usize> {
        if self.buttons.iter().any(|button| button.is_focused(window)) {
            self.focused = None;
            return None;
        }
        let now = (0..self.widgets.len()).find(|&index| {
            self.focus_handles(index, cx)
                .iter()
                .any(|focus| focus.is_focused(window))
        });
        if now.is_none() || now == self.focused {
            return None;
        }
        self.focused = now;
        now
    }

    /// Shows changes the controller made to a control in the field that edits it.
    fn show_values(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (widget, control) in self.widgets.iter().zip(self.controller.controls()) {
            match widget {
                Widget::Field(Some(state))
                | Widget::Colour {
                    text: Some(state), ..
                } if state.read(cx).value().as_ref() != control.text => {
                    let text = SharedString::from(control.text.clone());
                    state.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                Widget::Area(Some(state)) if state.read(cx).value().as_ref() != control.text => {
                    let text = SharedString::from(control.text.clone());
                    state.update(cx, |state, cx| state.set_value(text, window, cx));
                }
                Widget::List(list) => {
                    list.update(cx, |list, cx| {
                        list.show(control.selected, &control.text, cx)
                    });
                }
                _ => {}
            }
        }
    }

    fn step(&mut self, index: usize, steps: i32, cx: &mut Context<Self>) {
        self.change(index, |control| control.step_number(steps), cx);
    }

    fn hold_step(&mut self, index: usize, steps: i32, cx: &mut Context<Self>) {
        self.step(index, steps, cx);
        self.hold = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOLD_DELAY).await;
            while this
                .update(cx, |view, cx| view.step(index, steps, cx))
                .is_ok()
            {
                cx.background_executor().timer(HOLD_REPEAT).await;
            }
        }));
    }

    fn drag_number(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        let across = f32::from(to.x).trunc() - f32::from(drag.at.x).trunc();
        let down = f32::from(to.y).trunc() - f32::from(drag.at.y).trunc();
        let steps = if down.abs() >= across.abs() && down.abs() >= 8.0 {
            if down > 0.0 { -1 } else { 1 }
        } else if across.abs() > down.abs() && across.abs() >= 10.0 {
            if across < 0.0 { -10 } else { 10 }
        } else {
            return;
        };
        drag.at = to;
        let index = drag.index;
        self.step(index, steps, cx);
    }

    fn stepper(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let arrow = |up: bool, cx: &mut Context<Self>| {
            let steps = if up { 1 } else { -1 };
            div()
                .id((if up { "numberUp" } else { "numberDown" }, index))
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .border_l_1()
                .when(!up, |d| d.border_t_1())
                .border_color(rgba(c.line))
                .bg(rgba(c.panel))
                .hover(move |s| s.bg(rgba(c.raised)))
                .active(move |s| s.bg(rgba(c.select)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(focus) = this.focus_handles(index, cx).first() {
                            window.focus(focus, cx);
                        }
                        this.hold_step(index, steps, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.hold = None),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.hold = None),
                )
                .flex()
                .items_center()
                .justify_center()
                .children(icon_element(
                    if up { "chevron-up" } else { "chevron-down" },
                    STEP_ICON,
                    c.text,
                    false,
                    window,
                    cx,
                ))
        };
        div()
            .absolute()
            .top(px(1.0))
            .bottom(px(1.0))
            .right(px(1.0))
            .w(px(STEPPER_WIDTH))
            .flex()
            .flex_col()
            .child(arrow(true, cx))
            .child(arrow(false, cx))
    }

    fn number(
        &self,
        index: usize,
        name: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = &self.controller.controls()[index];
        let steps = control.step().is_some();
        let whole = control.spec.kind == "intedit";
        let right = if steps { STEPPER_WIDTH + 4.0 } else { 8.0 };
        let mut cell = div()
            .relative()
            .w_full()
            .min_w(px(96.0))
            .h(px(24.0))
            .child(text_width(control.text.clone()).pl(px(8.0)).pr(px(right)))
            .child(self.text_field(index, name, right, cx));
        if steps {
            cell = cell
                .child(self.stepper(index, window, cx))
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    let steps = match event.keystroke.key.as_str() {
                        "up" => 1,
                        "down" => -1,
                        "pageup" => 10,
                        "pagedown" => -10,
                        _ => return,
                    };
                    this.step(index, steps, cx);
                    cx.stop_propagation();
                }))
                .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                    let units = wheel_units(event);
                    this.change(index, |control| control.apply_wheel(units), cx);
                    cx.stop_propagation();
                }));
        }
        if whole {
            cell = cell.capture_any_mouse_down(cx.listener(
                move |this, event: &MouseDownEvent, window, cx| {
                    if event.button != MouseButton::Right {
                        return;
                    }
                    if let Some(focus) = this.focus_handles(index, cx).first() {
                        window.focus(focus, cx);
                    }
                    this.drag = Some(Drag {
                        index,
                        at: event.position,
                    });
                    cx.stop_propagation();
                    cx.notify();
                },
            ));
        }
        cell.into_any_element()
    }

    fn text_field(&self, index: usize, name: String, right: f32, cx: &Context<Self>) -> AnyElement {
        let control = &self.controller.controls()[index];
        let (Widget::Field(state) | Widget::Colour { text: state, .. }) = &self.widgets[index]
        else {
            return div().into_any_element();
        };
        let Some(state) = state else {
            return field_frame(FieldLook::default(), &ControlColours::active(cx))
                .w_full()
                .into_any_element();
        };
        let mut field = TextField::new(("scriptField", index), state)
            .aria_label(name)
            .invalid(control.bad)
            .trailing(div(), right);
        if control.spec.kind == "alpha" || is_colour_kind(&control.spec.kind) {
            field = field.font(UiFont::mono_family(cx), BODY_TEXT);
        }
        field.into_any_element()
    }

    fn text_area(
        &self,
        index: usize,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = &self.controller.controls()[index];
        let sizer =
            control
                .text
                .split('\n')
                .fold(div().whitespace_nowrap().invisible(), |lines, line| {
                    lines.child(SharedString::from(
                        if line.is_empty() { " " } else { line }.to_owned(),
                    ))
                });
        let Widget::Area(state) = &self.widgets[index] else {
            return div().into_any_element();
        };
        let focus = state.as_ref().map(|s| s.read(cx).focus_handle(cx));
        let editing = focus.as_ref().is_some_and(|f| f.is_focused(window));
        let look = FieldLook {
            editing,
            keyboard_focus: focus.as_ref().is_some_and(|f| tab_focused(f, window, cx)),
            ..FieldLook::default()
        };
        let leave = |back: bool| {
            move |window: &mut Window, cx: &mut App| {
                if back {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                mark_focused_as_tab(window, cx);
                cx.stop_propagation();
            }
        };
        let (next, previous) = (leave(false), leave(true));
        let line_height = UiFont::label_height(cx);
        let mut frame = field_frame(look, &ControlColours::active(cx))
            .items_start()
            .size_full()
            .line_height(line_height)
            .min_w(px(120.0))
            .min_h(px(2.0 * BODY_TEXT * 1.5 + 12.0))
            .capture_action(move |_: &IndentInline, window, cx| next(window, cx))
            .capture_action(move |_: &OutdentInline, window, cx| previous(window, cx))
            .capture_action(cx.listener(|this, action: &Enter, _, cx| {
                if action.secondary {
                    this.press_enter(cx);
                    cx.stop_propagation();
                }
            }))
            .child(sizer.px(px(7.0)).py(px(5.0)));
        if let Some(state) = state {
            frame = frame.child(
                div().absolute().inset_0().pl(px(3.0)).py(px(5.0)).child(
                    Textarea::new(state)
                        .appearance(false)
                        .xsmall()
                        .size_full()
                        .text_size(px(BODY_TEXT))
                        .line_height(line_height)
                        .aria_label(name),
                ),
            );
        }
        frame.into_any_element()
    }

    fn colour(&self, index: usize, name: String, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let control = &self.controller.controls()[index];
        let Widget::Colour { swatch, .. } = &self.widgets[index] else {
            return div().into_any_element();
        };
        let with_alpha = control.spec.kind == "coloralpha";
        let fill = control.colour.to_gpui_rgba();
        let chip = div()
            .relative()
            .flex_none()
            .w(px(28.0))
            .h(px(16.0))
            .when(with_alpha, |chip| {
                chip.child(
                    canvas(
                        |_, _, _| {},
                        |bounds, _, window, _| {
                            for row in 0..4 {
                                for column in 0..7 {
                                    let corner = bounds.origin
                                        + point(px(column as f32 * 4.0), px(row as f32 * 4.0));
                                    let square = Bounds::new(corner, gpui::size(px(4.0), px(4.0)));
                                    let dark = (row + column) % 2 == 1;
                                    window.paint_quad(gpui::fill(
                                        square,
                                        gpui::rgb(if dark { 0xbbbbbb } else { 0xffffff }),
                                    ));
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(fill)
                    .border_1()
                    .border_color(rgba(c.control)),
            );
        let swatches = self.swatches.clone();
        let anchor = canvas(
            move |bounds, _, _| {
                swatches.borrow_mut().insert(index, bounds);
            },
            |_, _, _, _| {},
        );
        div()
            .w_full()
            .flex()
            .flex_row_for(self.dir(cx))
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(SWATCH_BUTTON_WIDTH))
                    .child(anchor.absolute().inset_0())
                    .child(
                        Button::new(("colorPick", index), name.clone())
                            .min_width(SWATCH_BUTTON_WIDTH)
                            .content(chip)
                            .track_focus(swatch)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_colour(index, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex_grow_1()
                    .w(px(120.0))
                    .min_w(px(96.0))
                    .child(self.text_field(index, name, 8.0, cx)),
            )
            .into_any_element()
    }

    fn set_colour(&mut self, index: usize, colour: ScriptColour, cx: &mut Context<Self>) {
        self.change(index, |control| control.set_colour(colour), cx);
    }

    fn pick_colour(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(colours) = self.own.as_ref().and_then(|own| own.colours.clone()) else {
            return;
        };
        let unreported = colours.update(cx, |colours, cx| colours.accept_for_reopen(cx));
        if let (Some(colour), Some(last)) = (unreported, self.colouring.take()) {
            self.set_colour(last.index, picked_colour(colour), cx);
        }
        let control = &self.controller.controls()[index];
        let before = control.colour;
        let options = ColourPickerOptions {
            title: self.controller.name_for(index).into(),
            has_alpha: control.spec.kind == "coloralpha",
            anchor: self.swatches.borrow().get(&index).copied(),
            ..ColourPickerOptions::default()
        };
        self.colouring = Some(Colouring { index, before });
        let initial = TagColour {
            r: before.r,
            g: before.g,
            b: before.b,
            a: before.ass_transparency(),
        };
        colours.update(cx, |colours, cx| colours.open_with(initial, options, cx));
        cx.notify();
    }

    fn on_colour(
        &mut self,
        colours: &Entity<ColourPopover>,
        event: &ColourPopoverEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Colouring { index, before }) = self.colouring else {
            return;
        };
        match event {
            ColourPopoverEvent::Preview(colour) => {
                self.set_colour(index, picked_colour(*colour), cx);
                return;
            }
            ColourPopoverEvent::Cancel => self.set_colour(index, before, cx),
            ColourPopoverEvent::Accept(_) => {}
            ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => return,
        }
        if colours.read(cx).is_open() {
            return;
        }
        self.colouring = None;
        if let Widget::Colour { swatch, .. } = &self.widgets[index] {
            window.focus(swatch, cx);
        }
    }

    fn control(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let control = &self.controller.controls()[index];
        let name = self.controller.name_for(index);
        match &self.widgets[index] {
            Widget::Label => {
                let mut lines = div()
                    .whitespace_nowrap()
                    .pr(px(1.0))
                    .text_align_for(self.dir(cx));
                let mut marked = false;
                for line in control.spec.label.split('\n') {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let has_mark = parse_mnemonic(line).mnemonic.is_some();
                    lines = lines.child(
                        div()
                            .min_h(UiFont::label_height(cx))
                            .child(mnemonic_text(line, self.alt_held && !marked)),
                    );
                    marked |= has_mark;
                }
                lines.into_any_element()
            }
            Widget::Field(_) if is_numeric_kind(&control.spec.kind) => {
                self.number(index, name, window, cx)
            }
            Widget::Field(_) => div()
                .w_full()
                .min_w(px(120.0))
                .child(self.text_field(index, name, 8.0, cx))
                .into_any_element(),
            Widget::Area(_) => self.text_area(index, name, window, cx),
            Widget::Check(focus) => {
                let label = &control.spec.label;
                let name = parse_mnemonic(label).text.into_owned();
                CheckBox::new(("scriptCheck", index), name)
                    .content(mnemonic_text(label, self.alt_held))
                    .checked(control.checked)
                    .track_focus(focus)
                    .on_toggle({
                        let this = cx.entity().downgrade();
                        move |checked, _, cx| {
                            this.update(cx, |view, cx| {
                                view.change(index, |control| control.checked = checked, cx);
                            })
                            .ok();
                        }
                    })
                    .into_any_element()
            }
            Widget::List(list) => list.clone().into_any_element(),
            Widget::Colour { .. } => self.colour(index, name, cx),
        }
    }

    fn cell(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let control = self.control(index, window, cx);
        let spec = &self.controller.controls()[index].spec;
        let open = match &self.widgets[index] {
            Widget::List(list) => list.read(cx).is_open(),
            _ => false,
        };
        let hint = (!open).then(|| SharedString::from(spec.hint.clone()));
        let valued = dialog_value_type(&spec.kind) != DialogValueType::None;
        let marker = (!self.embedded && valued && self.controller.differs(index)).then(|| {
            let accent = ControlColours::active(cx).accent;
            let tip = tr_1(
                "automation-changed-from-the-script-s-32244b20",
                &self.controller.script_value_text(index),
            );
            let bar = div()
                .id(("marker", index))
                .size_full()
                .cursor_pointer()
                .pl(px(2.0))
                .child(div().w(px(2.0)).h_full().bg(rgba(accent)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.reset_control(index);
                    cx.notify();
                }));
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(-MARKER_ROOM))
                .w(px(MARKER_ROOM))
                .child(with_tooltip(bar, Some(tip.into())))
        });
        let body = div()
            .id(("controlBody", index))
            .size_full()
            .aria_description(self.controller.accessible_description(index))
            .child(control);
        div()
            .id(("control", index))
            .relative()
            .size_full()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(index);
                } else if this.hovered == Some(index) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .child(with_tooltip(body, hint))
            .children(marker)
            .into_any_element()
    }

    fn form(&self, window: &mut Window, cx: &mut Context<Self>) -> FormGrid {
        let order = self.controller.ordered_control_indices();
        let specs: Vec<_> = order
            .iter()
            .map(|&index| &self.controller.controls()[index].spec)
            .collect();
        let places = placements(&specs);
        let cells = places
            .into_iter()
            .zip(order)
            .map(|(place, &index)| (place, self.cell(index, window, cx)))
            .collect();
        FormGrid::new(cells, self.rects.clone(), self.dir(cx).is_rtl())
    }

    fn grid(
        &self,
        reveal: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let grid = self.form(window, cx);
        let order = self.controller.ordered_control_indices();
        let overflows = self.scroll.max_offset().y > px(0.5);
        let (scroll, rects) = (self.scroll.clone(), self.rects.clone());
        let position = reveal.and_then(|index| order.iter().position(|&i| i == index));
        let after_layout = canvas(
            move |_, window, _| {
                if overflows != (scroll.max_offset().y > px(0.5)) {
                    window.refresh();
                }
                let rect = position.and_then(|at| rects.borrow().get(at).copied());
                if rect.is_some_and(|rect| reveal_cell(&scroll, rect)) {
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        );
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow_1()
            .min_h_0()
            .child(
                div()
                    .id("automationDialogScroll")
                    .flex()
                    .flex_row()
                    .flex_grow_1()
                    .min_h_0()
                    .pl(px(MARKER_ROOM))
                    .pr(px(SCROLL_ROOM))
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(grid),
            )
            .child(after_layout.absolute().size_0())
            .when(overflows, |area| {
                area.child(
                    div().absolute().top_0().bottom_0().right_0().child(
                        ScrollBar::vertical("automationDialogScrollBar", &self.scroll)
                            .style(ScrollBarStyle::Grid),
                    ),
                )
            })
    }

    fn hint(&self) -> String {
        let strip = |index: Option<usize>| {
            index
                .map(|index| self.controller.controls()[index].strip_text())
                .filter(|text| !text.is_empty())
        };
        strip(self.hovered)
            .or_else(|| strip(self.focused))
            .unwrap_or_default()
    }

    /// The hint strip, as tall as its longest possible text up to three lines.
    fn hint_strip(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let longest: Vec<String> = self
            .controller
            .controls()
            .iter()
            .map(ControlState::longest_strip_text)
            .filter(|text| !text.is_empty())
            .collect();
        if longest.is_empty() {
            return None;
        }
        let c = ControlColours::active(cx);
        let line = UiFont::label_height(cx);
        let dir = self.dir(cx);
        Some(
            div()
                .flex_none()
                .w_0()
                .min_w_full()
                .border_t_1()
                .border_color(rgba(c.line))
                .pt(px(8.0))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_row()
                        .min_h(line)
                        .max_h(line * HINT_LINES)
                        .overflow_hidden()
                        .children(longest.into_iter().map(|text| {
                            div()
                                .flex_none()
                                .w_full()
                                .invisible()
                                .child(SharedString::from(text))
                        }))
                        .child(
                            div()
                                .id("automationHintText")
                                .absolute()
                                .inset_0()
                                .line_clamp(HINT_LINES as usize)
                                .text_ellipsis()
                                .text_align_for(dir)
                                .text_color(rgba(c.muted))
                                .child(SharedString::from(self.hint())),
                        ),
                ),
        )
    }

    fn notice_bar(&self, window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
        let text = SharedString::from(self.controller.notice().to_owned());
        if text.is_empty() {
            return None;
        }
        let c = ControlColours::active(cx);
        let icon = icon_element(
            NoticeSeverity::Info.icon_role(),
            16.0,
            c.text,
            false,
            window,
            cx,
        );
        Some(
            div()
                .id("automationDialogNotice")
                .role(gpui::accesskit::Role::Alert)
                .aria_label(text.clone())
                .flex_none()
                .w_0()
                .min_w_full()
                .flex()
                .flex_row_for(self.dir(cx))
                .items_center()
                .gap(px(8.0))
                .py(px(5.0))
                .pl(px(10.0))
                .pr(px(6.0))
                .bg(rgba(c.raised))
                .border_y_1()
                .border_color(rgba(c.line))
                .children(icon.map(|icon| div().flex_none().child(icon)))
                .child(div().flex_1().min_w_0().child(text)),
        )
    }

    fn menu_items(&self) -> Vec<MenuItem> {
        let rows = self.controller.preset_rows();
        let project = self.controller.has_project();
        let preset = |command: &'static str, name: &str, tier: Tier, move_item: bool| {
            LiteralMenuItem::new(command, SharedString::from(name.replace('&', "&&")))
                .args(args_of(name, tier, move_item))
                .enabled(true)
        };
        let detail = |item: LiteralMenuItem, tier: Tier| {
            if project {
                item.detail(tier_word(tier))
            } else {
                item
            }
        };
        let mut presets: Vec<MenuItem> = rows
            .iter()
            .map(|row| {
                let mut item = detail(preset(PRESET, &row.name, row.tier, false), row.tier)
                    .enabled(!row.hidden);
                if project {
                    item = item.icon(tier_id(row.tier));
                }
                if row.hidden {
                    item = item.help(tr("automation-hidden-by-the-project-s"));
                }
                item.into()
            })
            .collect();
        presets.push(MenuItem::Separator);
        presets.push(
            LiteralMenuItem::new(SAVE_PRESET, tr("automation-save-as-preset-e82aa9c7"))
                .icon("save-as")
                .enabled(true)
                .into(),
        );
        presets.push(MenuItem::Separator);
        if project {
            for (id, label, from, move_item) in [
                (
                    "dialogCopyToProjectMenu",
                    "automation-copy-to-project",
                    Tier::Mine,
                    false,
                ),
                (
                    "dialogCopyToMineMenu",
                    "automation-copy-to-yours",
                    Tier::Project,
                    false,
                ),
                (
                    "dialogMoveToProjectMenu",
                    "automation-move-to-project",
                    Tier::Mine,
                    true,
                ),
                (
                    "dialogMoveToMineMenu",
                    "automation-move-to-yours",
                    Tier::Project,
                    true,
                ),
            ] {
                let items: Vec<MenuItem> = rows
                    .iter()
                    .filter(|row| row.tier == from)
                    .map(|row| preset(SEND_PRESET, &row.name, from, move_item).into())
                    .collect();
                presets.push(
                    MenuItem::submenu(id, label, items).submenu_icon(if move_item {
                        "move-to-tier"
                    } else {
                        "copy-to-tier"
                    }),
                );
            }
            presets.push(MenuItem::Separator);
        }
        let deletable: Vec<MenuItem> = rows
            .iter()
            .filter(|row| !row.hidden)
            .map(|row| detail(preset(DELETE_PRESET, &row.name, row.tier, false), row.tier).into())
            .collect();
        presets.push(
            MenuItem::submenu(
                "dialogDeletePresetMenu",
                "automation-delete-preset",
                deletable,
            )
            .submenu_icon("delete"),
        );
        vec![
            LiteralMenuItem::new(LAST_USED, tr("automation-last-used"))
                .icon("dialog-memory")
                .enabled(self.controller.has_last_used())
                .into(),
            MenuItem::submenu("dialogPresetsMenu", "automation-presets", presets)
                .submenu_icon("dialog-memory"),
            MenuItem::Separator,
            LiteralMenuItem::new(RESET, tr("automation-reset-to-the-script-s"))
                .icon("restore-default")
                .enabled(true)
                .into(),
        ]
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = context_menu_for(window.window_handle().window_id(), cx);
        let (Some(menu), Some(button)) = (menu, self.more.get()) else {
            return;
        };
        self.menu_changes = Some(cx.observe(&menu, |_, _, cx| cx.notify()));
        let height = 3.0 * MENU_ROW_HEIGHT + 5.0;
        let anchor = point(
            button.left(),
            (button.top() - px(height + 4.0)).max(px(0.0)),
        );
        let this = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(anchor, self.menu_items()).on_activate(
            move |command, args, window, cx| {
                this.update(cx, |view, cx| view.run_menu(command, args, window, cx))
                    .is_ok()
            },
        );
        show_context_menu(window, cx, spec);
        cx.notify();
    }

    fn run_menu(
        &mut self,
        command: &str,
        args: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = args["name"].as_str().unwrap_or_default().to_owned();
        let tier = if args["tier"] == tier_id(Tier::Project) {
            Tier::Project
        } else {
            Tier::Mine
        };
        match command {
            LAST_USED => self.controller.fill_last_used(),
            PRESET => self.controller.fill_preset(&name, tier),
            RESET => self.controller.reset_all_to_script(),
            SAVE_PRESET => self.open_save(window, cx),
            SEND_PRESET => self.send_preset(name, tier, args["move"] == true, window, cx),
            DELETE_PRESET => self.ask_delete(name, tier, cx),
            _ => {}
        }
        cx.notify();
    }

    fn send_preset(
        &mut self,
        name: String,
        from: Tier,
        move_item: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(suggestion) = self.controller.preset_clash(&name, from) else {
            self.controller
                .send_preset(&name, from, &ClashChoice::default(), move_item, cx);
            return;
        };
        let word = |copy: &str, moved: &str| tr(if move_item { moved } else { copy });
        let accept = SharedString::from(word("automation-copy", "automation-move"));
        let text = match from {
            Tier::Mine => "automation-the-project-already-has-a",
            Tier::Project => "automation-you-already-have-a-preset",
        };
        let row = ClashRow {
            name: name.clone().into(),
            suggestion: suggestion.into(),
            ..ClashRow::default()
        };
        let mut spec = ClashReviewSpec::new(
            "presetClashes",
            word("automation-copy-preset", "automation-move-preset"),
            tr_1(text, &name),
            vec![row],
        );
        spec.accept_text = Some(Rc::new(move |_| accept.clone()));
        let names = cx.entity().downgrade();
        spec.name_taken = Some(Rc::new(move |new_name, _, cx| {
            names.upgrade().is_some_and(|view| {
                let rows = view.read(cx).controller.preset_rows();
                rows.iter()
                    .any(|row| row.tier == other_tier(from) && row.name == new_name)
            })
        }));
        let this = cx.entity().downgrade();
        let i18n = self.i18n.clone();
        cx.defer_in(window, move |_, window, cx| {
            open_clash_review(spec, i18n, window, cx, move |results, _, cx| {
                let Some(result) = results.and_then(|results| results.into_iter().next()) else {
                    return;
                };
                let choice = ClashChoice {
                    action: match result.action {
                        ClashAction::Replace | ClashAction::Merge => TierClash::Replace,
                        ClashAction::Rename => TierClash::Rename,
                        ClashAction::Skip => TierClash::Skip,
                    },
                    new_name: result.new_name,
                };
                this.update(cx, |view, cx| {
                    if view.controller.is_open() {
                        view.controller
                            .send_preset(&name, from, &choice, move_item, cx);
                    }
                })
                .ok();
            });
        });
    }

    fn ask_delete(&mut self, name: String, tier: Tier, cx: &mut Context<Self>) {
        let Some(own) = &self.own else {
            return;
        };
        let spec = MessageBoxSpec {
            title: tr("automation-delete-preset"),
            text: tr_1("automation-delete-the-preset", &name),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "delete",
                    tr("automation-delete"),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    tr("automation-cancel"),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..MessageBoxSpec::default()
        };
        self.deleting = Some((name, tier));
        own.question
            .update(cx, |question, cx| question.ask(spec, cx));
    }

    fn open_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("automation-preset-name")));
        let subscriptions = [
            cx.observe(&name, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &self.i18n.clone(),
                window,
                |this, _, _: &LocaleChanged, window, cx| {
                    if let Some(save) = &this.save {
                        save.name.update(cx, |field, cx| {
                            field.set_placeholder(tr("automation-preset-name"), window, cx)
                        });
                    }
                },
            ),
        ];
        self.save = Some(SavePopover {
            name,
            return_focus: window.focused(cx),
            _subscriptions: subscriptions,
        });
    }

    fn close_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(back) = self.save.take().and_then(|save| save.return_focus) {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn save_as(&mut self, tier: Tier, window: &mut Window, cx: &mut Context<Self>) {
        let Some(save) = &self.save else {
            return;
        };
        let name = save.name.read(cx).value();
        if !name.trim().is_empty() {
            self.controller.save_preset(&name, tier, cx);
            self.close_save(window, cx);
        }
    }

    fn save_popover(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let save = self.save.as_ref()?;
        let c = ControlColours::active(cx);
        let name = save.name.read(cx).value().trim().to_owned();
        let project = self.controller.has_project();
        let tier = if project {
            self.controller.save_tier()
        } else {
            Tier::Mine
        };
        let taken = self
            .controller
            .preset_rows()
            .iter()
            .any(|row| row.name == name && row.tier == tier);
        let this = cx.entity().downgrade();
        let act = |f: fn(&mut Self, Tier, &mut Window, &mut Context<Self>)| {
            let this = this.clone();
            move |tier: Tier, window: &mut Window, cx: &mut App| {
                this.update(cx, |view, cx| f(view, tier, window, cx)).ok();
            }
        };
        let close = {
            let this = this.clone();
            move |_: &mut Window, cx: &mut App| {
                this.update(cx, |view, cx| {
                    view.save = None;
                    cx.notify();
                })
                .ok();
            }
        };
        let field = div()
            .w(px(260.0))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "enter" && !event.keystroke.modifiers.modified() {
                    this.save_as(tier, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                TextField::new("presetName", &save.name).aria_label(tr("automation-preset-name")),
            );
        let warning = taken.then(|| {
            div()
                .max_w(px(260.0))
                .text_color(rgba(c.muted))
                .child(tr_1("automation-a-preset-named-exists-saving", &name))
        });
        let plain = tr(if taken {
            "automation-replace"
        } else {
            "automation-save-59776579"
        });
        let actions = div()
            .flex()
            .flex_row_for(self.dir(cx))
            .justify_end()
            .gap(px(8.0))
            .child(
                TierSaveButton::new("presetSaveTier", &self.i18n, plain, tier, project)
                    .disabled(name.is_empty())
                    .on_save(act(Self::save_as))
                    .on_tier_change(act(|view, tier, _, cx| {
                        view.controller.set_save_tier(tier, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("presetCancel", tr("automation-cancel"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_save(window, cx))),
            );
        Some(
            Popover::new(
                "savePresetPopover",
                self.more.get(),
                tr("automation-save-as-preset-b6c259f6"),
            )
            .show_title(true)
            .initial_focus(&save.name.read(cx).focus_handle(cx))
            .on_keep(close.clone())
            .on_revert(close)
            .child(field)
            .children(warning)
            .child(actions),
        )
    }

    fn watch_alt(&self, element: gpui::Div, cx: &Context<Self>) -> gpui::Div {
        element.on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
            if this.alt_held != event.modifiers.alt {
                this.alt_held = event.modifiers.alt;
                cx.notify();
            }
        }))
    }
}

/// Scrolls `rect` into view with 4 px to spare; `false` when it already is.
fn reveal_cell(scroll: &ScrollHandle, rect: Bounds<Pixels>) -> bool {
    let view = scroll.bounds().size;
    let range = scroll.max_offset();
    let old = scroll.offset();
    let along = |at: Pixels, start: Pixels, end: Pixels, room: Pixels, last: Pixels| {
        let shown = -at;
        if start < shown {
            -(start - px(4.0)).max(px(0.0))
        } else if end > shown + room {
            -(end - room + px(4.0)).min(last)
        } else {
            at
        }
    };
    let left = rect.left() + px(MARKER_ROOM);
    let right = rect.right() + px(MARKER_ROOM);
    let next = point(
        along(old.x, left, right, view.width - px(SCROLL_ROOM), range.x),
        along(old.y, rect.top(), rect.bottom(), view.height, range.y),
    );
    if next == old {
        return false;
    }
    scroll.set_offset(next);
    true
}

impl DialogContent for ScriptDialogView {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.controller.remembers() {
            return Vec::new();
        }
        self.controller.sync_i18n();
        let open = context_menu_for(window.window_handle().window_id(), cx)
            .is_some_and(|menu| menu.read(cx).is_open());
        let recorder = self.more.clone();
        let side = button_height(window, cx);
        let label = tr("workspace-more-options");
        let ink = ControlColours::active(cx).text;
        let icon = icon_element("panel-menu", 16.0, ink, false, window, cx);
        let mut button = Button::new("automationDialogMore", label.clone())
            .min_width(side)
            .content(div().flex_none().children(icon))
            .checked(open)
            .on_click(cx.listener(|this, _, window, cx| this.open_menu(window, cx)));
        if !open {
            button = button.tooltip(label);
        }
        let button = div().relative().w(px(side)).child(button).child(
            canvas(
                move |bounds, _, _| recorder.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        vec![self.watch_alt(button, cx).into_any_element()]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let enter = self.controller.enter_button();
        self.controller
            .buttons()
            .iter()
            .zip(&self.buttons)
            .enumerate()
            .map(|(index, (label, focus))| {
                let name = parse_mnemonic(label).text.into_owned();
                let mut button = Button::new(("dialogButton", index), name)
                    .content(mnemonic_text(label, self.alt_held))
                    .track_focus(focus)
                    .on_click(cx.listener(move |this, _, _, cx| this.press(index, cx)));
                if index == enter {
                    button = button.primary();
                }
                self.watch_alt(div().child(button), cx).into_any_element()
            })
            .collect()
    }
}

impl Render for ScriptDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.controller.sync_i18n();
        let measuring = Some(window.window_handle().window_id()) == self.opener;
        let mut reveal = None;
        if !measuring {
            if self.own.is_none() {
                self.enter_own_window(window, cx);
            }
            self.show_values(window, cx);
            reveal = self.track_focus(window, cx);
        }
        let notice = self.notice_bar(window, cx);
        let grid = if self.embedded {
            let form = self.form(window, cx);
            div()
                .flex()
                .flex_row()
                .pl(px(MARKER_ROOM))
                .pr(px(SCROLL_ROOM))
                .child(form)
                .into_any_element()
        } else {
            self.grid(reveal, window, cx).into_any_element()
        };
        let strip = self.hint_strip(cx);
        let save = self.save_popover(cx);
        let layers = self.own.as_ref().filter(|_| !measuring).map(|own| {
            div()
                .absolute()
                .size_0()
                .child(own.question.clone())
                .child(own.dialogs.clone())
                .children(own.colours.clone())
        });
        let drag = self.drag.is_some().then(|| {
            let (moved, released) = (cx.entity().downgrade(), cx.entity().downgrade());
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            moved
                                .update(cx, |view, cx| view.drag_number(event.position, cx))
                                .ok();
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.button == MouseButton::Right {
                            released
                                .update(cx, |view, cx| {
                                    view.drag = None;
                                    cx.notify();
                                })
                                .ok();
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        });
        self.watch_alt(div(), cx)
            .id("automationDialogContent")
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .flex_grow_1()
            .min_h_0()
            .when(!self.embedded, |content| content.pt(px(CONTENT_TOP)))
            .gap(px(SECTION_GAP))
            .font_weight(FontWeight::NORMAL)
            .children(notice)
            .child(grid)
            .children(strip)
            .children(layers)
            .children(drag)
            .children(save.map(|save| div().absolute().size_0().child(save)))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_lua_protocol::{DialogControl, DialogRequest, DialogValue};

    use super::*;
    use crate::script_dialog::DialogShownOptions;

    fn two_row_dialog(items: &[String]) -> ScriptDialogController {
        let label = DialogControl {
            kind: "label".to_owned(),
            label: "Style".to_owned(),
            width: 1,
            height: 1,
            ..DialogControl::default()
        };
        let list = DialogControl {
            kind: "dropdown".to_owned(),
            name: "style".to_owned(),
            y: 1,
            width: 1,
            height: 1,
            text: items[0].clone(),
            items: items.to_vec(),
            ..DialogControl::default()
        };
        let request = DialogRequest {
            controls: vec![label, list],
            ..DialogRequest::default()
        };
        let mut controller = ScriptDialogController::new();
        let shown = DialogShownOptions::default();
        controller.present("Macro", request, Box::new(|_| {}), "", shown);
        controller
    }

    #[gpui::test]
    fn a_long_list_opens_larger_than_its_small_dialog_and_every_item_can_be_picked(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
        });
        let items: Vec<String> = (1..=60)
            .map(|n| format!("Karaoke style with a rather long name, number {n:02}"))
            .collect();
        let i18n = cx.new(|_| I18nEntity::bundled());
        let host_i18n = i18n.clone();
        let (_, main) = cx.add_window_view(|_, _| DialogHost::new(host_i18n));
        let dialog = main
            .cx
            .update(|cx| open_script_dialog(two_row_dialog(&items), None, i18n, cx))
            .expect("the window has a dialog host");
        main.run_until_parked();
        assert!(!main.update(|_, cx| hikari_shell::is_modal_dialog_open(cx)));
        let own = main.update(|_, cx| dialog.window.window(cx)).expect("open");
        let mut in_dialog = VisualTestContext::from_window(own, main);
        in_dialog.update(|window, cx| {
            window.activate_window();
            dialog
                .view
                .update(cx, |view, cx| view.focus_control(1, window, cx));
        });
        let before = in_dialog.windows();
        let list_of = |cx: &mut VisualTestContext| {
            let list = cx.windows().into_iter().find(|w| !before.contains(w));
            VisualTestContext::from_window(list.expect("the list has its own window"), cx)
        };
        let open_list = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("space");
            list_of(cx)
        };
        let picked = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            assert_eq!(cx.windows().len(), before.len(), "the list closed");
            let values = cx.read(|cx| dialog.view.read(cx).controller.current_result(0).values);
            match &values[1] {
                DialogValue::Text(text) => text.clone(),
                other => panic!("{other:?}"),
            }
        };

        let mut list = open_list(&mut in_dialog);
        let screen = list.update(|window, cx| window.display(cx).unwrap().visible_bounds());
        let (small, large) = (
            in_dialog.update(|window, _| window.bounds()),
            list.update(|window, _| window.bounds()),
        );
        assert!(large.size.height > small.size.height, "{small:?} {large:?}");
        assert_eq!(large.intersect(&screen), large);
        list.simulate_keystrokes(&["pagedown"; 8].join(" "));
        list.simulate_keystrokes("enter");
        assert_eq!(picked(&mut in_dialog), items[59]);

        let mut list = open_list(&mut in_dialog);
        list.simulate_input("ber 37");
        list.simulate_keystrokes("enter");
        assert_eq!(picked(&mut in_dialog), items[36]);

        in_dialog.simulate_keystrokes("b e r space 5");
        let mut list = list_of(&mut in_dialog);
        let fitted = list.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.bounds().size.height
        });
        assert!(fitted < large.size.height, "{fitted:?} for ten items");
        list.simulate_keystrokes("enter");
        assert_eq!(picked(&mut in_dialog), items[49]);

        let mut list = open_list(&mut in_dialog);
        list.simulate_keystrokes("down escape");
        assert_eq!(picked(&mut in_dialog), items[49]);
        assert!(in_dialog.update(|_, cx| dialog.window.is_open(cx)));
    }
}
