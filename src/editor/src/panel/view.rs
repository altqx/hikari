use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, DispatchPhase, Div, ElementId, Entity, FontWeight, Hsla,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, ScrollDelta,
    ScrollEvent, SharedString, Size, Stateful, TextRun, WeakEntity, Window, anchored, canvas,
    deferred, div, point, prelude::*, px, size, svg,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{
    EditorTextRole, MarginSlot, STATUS_CHOICES, TimeFieldRole, status_message,
};
use hikari_shell::controls::{
    ComboPopupList, ControlColours, focus_outline, forget_tab_focus, tab_focused, with_tooltip,
};
use hikari_shell::{
    HotkeyWindow, KeymapHandle, LocaleDirectionExt as _, PANEL_CONTENT_PADDING, TypeRole, UiFont,
    UiFontStyled as _, active_theme, colour_to_rgba, open_button_shortcut_gesture,
    program_direction,
};
use hikari_theme::{Colour, IconBridge, IconColours, ResolvedTheme, ThemeMetrics};

mod as_it_was;
mod folded_menu;
mod inspector;
mod popovers;
mod run_strip;
mod strip;
mod suggestions;

use super::EditorPanel;
use crate::fields::{
    DraggedField, EditorFocusField, INSPECTOR_CHROME_X, InspectorHeights, InspectorSlot,
    InspectorStep, alignment_icon_role,
};
use crate::tag_buttons::visual_button_indices;
use crate::tag_popup::LINES_PER_NOTCH;

pub(super) const COLUMN_MARGIN_X: f32 = PANEL_CONTENT_PADDING;
const STRIP_SPACING: f32 = 2.0;
const STRIP_GAP: f32 = 8.0;
const TOOL: f32 = 24.0;
const RULE_WIDTH: f32 = 14.0;
const RULE_HEIGHT: f32 = 18.0;
const TAG_BUTTON_PADDING: f32 = 6.0;
const SLOT_SPACING: f32 = 6.0;
const LABEL_SPACING: f32 = 4.0;
const BOX_SPACING: f32 = 2.0;
const MARGIN_WIDTH: f32 = 56.0;
const MARGIN_MINIMUM: f32 = 44.0;
const LAYER_WIDTH: f32 = 50.0;
const LAYER_MINIMUM: f32 = 40.0;
const STYLE_MINIMUM: f32 = 84.0;
const VALUE_BOX_MINIMUM: f32 = 44.0;
const COMBO_RIGHT_PADDING: f32 = 26.0;
const BOX_WIDTH: f32 = 120.0;
const BOX_PADDING_X: f32 = 8.0 + COMBO_RIGHT_PADDING;
const VALUE_PADDING_X: f32 = 16.0;
const FIELD_INSET: f32 = 7.0;
const LAYER_INSET: f32 = 3.0;
const STYLE_INSET: f32 = 11.0;
const EDITABLE_INSET: f32 = 15.0;
const COUNTER_SPACING: f32 = 12.0;
const CHECK_INDICATOR: f32 = 14.0;
const CHECK_SPACING: f32 = 6.0;
const COLUMN_SPACING: f32 = 6.0;
const CAPTION_SHIFT: f32 = 8.0;
const TEXT_CHROME_Y: f32 = 2.0 * 6.0 + 2.0;

pub(super) const COLOUR_ICONS: [&str; 4] = [
    "colour-primary",
    "colour-secondary",
    "colour-outline",
    "colour-shadow",
];
const COLOUR_ACTIONS: [&str; 4] = [
    "EDITBOX_CHANGE_COLOR_PRIMARY",
    "EDITBOX_CHANGE_COLOR_SECONDARY",
    "EDITBOX_CHANGE_COLOR_OUTLINE",
    "EDITBOX_CHANGE_COLOR_SHADOW",
];
const COLOUR_KEYS: [&str; 4] = [
    "editor-primary-colour",
    "editor-secondary-colour-for-karaoke",
    "editor-border-colour",
    "editor-shadow-colour",
];
const FORMAT_TAGS: [(char, &str, &str, &str); 4] = [
    ('b', "tag-bold", "editor-bold", "EDITBOX_INSERT_BOLD"),
    ('i', "tag-italic", "editor-italic", "EDITBOX_INSERT_ITALIC"),
    (
        'u',
        "tag-underline",
        "editor-underline",
        "EDITBOX_CHANGE_UNDERLINE",
    ),
    (
        's',
        "tag-strikeout",
        "editor-strikeout",
        "EDITBOX_CHANGE_STRIKEOUT",
    ),
];

#[derive(Default, Clone)]
pub(super) struct Anchors {
    pub style: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub actor: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub effect: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub speaker: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub status: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub colours: [Rc<Cell<Option<Bounds<Pixels>>>>; 4],
    pub more: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub add: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub ai: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub tags: Rc<Cell<Vec<Bounds<Pixels>>>>,
}

fn record_bounds(cell: &Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement + use<> {
    record_bounds_outset(cell, 0.0)
}

fn record_field_bounds(cell: &Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement + use<> {
    record_bounds_outset(cell, 1.0)
}

fn record_bounds_outset(
    cell: &Rc<Cell<Option<Bounds<Pixels>>>>,
    border: f32,
) -> impl IntoElement + use<> {
    let cell = cell.clone();
    canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .top(px(-border))
        .left(px(-border))
        .right(px(-border))
        .bottom(px(-border))
}

fn with_tip(el: Stateful<Div>, tip: SharedString) -> Stateful<Div> {
    with_tooltip(el, Some(tip))
}

pub(super) fn icon(role: &str, size: f32, enabled: bool, window: &Window, cx: &App) -> AnyElement {
    let theme = active_theme(cx);
    let colours = IconColours::from_theme(&theme);
    let (ink, accent) = if enabled {
        (colours.normal, colours.accent)
    } else {
        (colours.disabled, colours.disabled)
    };
    if let Some(img) = IconBridge::try_global(cx).and_then(|bridge| {
        let rtl = program_direction(cx).is_rtl();
        bridge.icon_element(role, px(size), ink, accent, rtl, window)
    }) {
        return img.into_any_element();
    }
    svg()
        .path(format!("hikari/icons/{role}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(colour_to_rgba(ink))
        .into_any_element()
}

fn shortcut_text(action: &str, cx: &App) -> Option<String> {
    cx.try_global::<KeymapHandle>()?
        .0
        .read(cx)
        .keymap()
        .display_shortcut_for(action, Some(HotkeyWindow::Editor))
        .filter(|keys| !keys.is_empty())
}

fn tool_focus_outline(cx: &App) -> Div {
    focus_outline(ThemeMetrics::RADIUS, 0.0, &ControlColours::active(cx))
}

fn tool_frame(
    id: impl Into<ElementId>,
    theme: &ResolvedTheme,
    enabled: bool,
    checked: bool,
    down: bool,
) -> Stateful<Div> {
    let roles = theme.roles;
    let high_contrast = theme.theme_type.is_high_contrast();
    let base = div()
        .id(id)
        .flex_none()
        .h(px(TOOL))
        .min_w(px(TOOL))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if high_contrast && enabled && checked {
            colour_to_rgba(roles.accent())
        } else {
            gpui::rgba(0x0000_0000)
        })
        .when(checked && enabled, |el| {
            el.bg(colour_to_rgba(roles.select()))
        });
    if !enabled {
        return base;
    }
    let hover = roles.hover();
    let pressed = roles.pressed();
    let line = roles.line();
    base.when(down, |el| el.bg(colour_to_rgba(pressed)))
        .hover(move |s| {
            let s = s.bg(colour_to_rgba(hover));
            if high_contrast && !checked {
                s.border_color(colour_to_rgba(line))
            } else {
                s
            }
        })
        .active(move |s| s.bg(colour_to_rgba(pressed)))
}

#[derive(Clone, Copy)]
pub(super) struct ToolState {
    pub enabled: bool,
    pub checked: bool,
}

pub(super) fn tool_button(
    id: impl Into<ElementId>,
    role: &str,
    label: SharedString,
    tip: SharedString,
    state: ToolState,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = active_theme(cx);
    let el = tool_frame(id, &theme, state.enabled, state.checked, false)
        .w(px(TOOL))
        .a11y_button(label)
        .child(icon(role, 16.0, state.enabled, window, cx));
    with_tip(el, tip)
}

fn rule(theme: &ResolvedTheme) -> impl IntoElement + use<> {
    let panel = theme.roles.panel();
    div()
        .flex_none()
        .w(px(RULE_WIDTH))
        .h(px(RULE_HEIGHT))
        .flex()
        .justify_center()
        .child(
            div()
                .w(px(1.0))
                .h_full()
                .bg(colour_to_rgba(scale(panel, 1.0 / 1.1))),
        )
        .child(
            div()
                .w(px(1.0))
                .h_full()
                .bg(colour_to_rgba(scale(panel, 1.1))),
        )
}

fn scale(c: Colour, factor: f32) -> Colour {
    let channel = |v: u8| (f32::from(v) * factor).round().clamp(0.0, 255.0) as u8;
    Colour::from_rgba(channel(c.r()), channel(c.g()), channel(c.b()), c.a())
}

fn small_size(cx: &App) -> f32 {
    UiFont::current(cx).role_size(TypeRole::SMALL).into()
}

fn text_width(window: &Window, text: &str, size: f32, weight: FontWeight) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shared = SharedString::from(text.to_owned());
    let line = window
        .text_system()
        .shape_line(shared, px(size), &[run], None);
    f32::from(line.width).ceil()
}

fn chevron(colour: Colour) -> impl IntoElement + use<> {
    let ink = colour_to_rgba(colour);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.5));
            let o = bounds.origin;
            path.move_to(point(o.x, o.y));
            path.line_to(point(o.x + px(5.0), o.y + px(5.0)));
            path.line_to(point(o.x + px(10.0), o.y));
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .w(px(10.0))
    .h(px(5.0))
    .flex_none()
}

fn check_mark(colour: Colour) -> impl IntoElement + use<> {
    let ink = colour_to_rgba(colour);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.6));
            let o = bounds.origin;
            path.move_to(point(o.x + px(3.0), o.y + px(7.0)));
            path.line_to(point(o.x + px(6.0), o.y + px(10.0)));
            path.line_to(point(o.x + px(11.0), o.y + px(4.0)));
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .absolute()
    .size_full()
}

const TEXT_FIELD_PADDING_Y: f32 = 3.0;

pub(super) fn inspector_heights(cx: &App) -> InspectorHeights {
    let font = UiFont::current(cx);
    let small_text = f32::from(font.field_text_height(TypeRole::SMALL, cx));
    let body_text = f32::from(font.line_height);
    InspectorHeights {
        text_field: ThemeMetrics::CONTROL_HEIGHT.max(small_text + 2.0 * TEXT_FIELD_PADDING_Y),
        value_box: ThemeMetrics::CONTROL_HEIGHT.max(body_text),
    }
}

#[derive(Clone, Copy)]
struct FieldLook {
    enabled: bool,
    focused: bool,
    tabbed: bool,
    open: bool,
    pending: bool,
    hover_fill: bool,
}

fn field_background(
    id: impl Into<ElementId>,
    look: FieldLook,
    bg: Colour,
    cx: &App,
) -> Stateful<Div> {
    let colours = ControlColours::active(cx);
    let border = if !look.enabled {
        colours.field_border_disabled()
    } else if look.pending {
        colours.warning
    } else if look.focused || look.open {
        colours.accent
    } else {
        colours.field_border()
    };
    let hover = colours.field_border_hover();
    let hover_fill = look.hover_fill.then_some(colours.hover);
    let warning = colours.warning;
    div()
        .id(id)
        .relative()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(bg))
        .border_1()
        .border_color(colour_to_rgba(border))
        .when(look.enabled, |el| {
            let edged = !look.focused && !look.open && !look.pending;
            el.hover(move |s| {
                let s = if edged {
                    s.border_color(colour_to_rgba(hover))
                } else {
                    s
                };
                match hover_fill {
                    Some(fill) => s.bg(colour_to_rgba(fill)),
                    None => s,
                }
            })
        })
        .when(look.pending, |el| {
            el.child(
                div()
                    .absolute()
                    .top(px(-1.0))
                    .left(px(-1.0))
                    .right(px(-1.0))
                    .bottom(px(-1.0))
                    .border_1()
                    .border_color(colour_to_rgba(warning)),
            )
        })
        .when(look.tabbed, |el| {
            el.child(focus_outline(
                ThemeMetrics::RADIUS,
                1.0,
                &ControlColours::active(cx),
            ))
        })
}

impl EditorPanel {
    fn time_width(&self, window: &Window, cx: &App) -> f32 {
        text_width(window, "0:00:00.00", small_size(cx), FontWeight::NORMAL).ceil()
            + 8.0
            + 8.0
            + 2.0
    }

    fn status_text(&self, cx: &App) -> SharedString {
        let status = self.state.details().status;
        self.tr(status_message(status), cx)
    }

    fn status_minimum(&self, window: &Window, cx: &App) -> f32 {
        let widest = STATUS_CHOICES
            .into_iter()
            .map(|status| {
                let text = self.tr(status_message(status), cx);
                text_width(window, &text, small_size(cx), FontWeight::NORMAL)
            })
            .fold(0.0, f32::max);
        STYLE_INSET + widest.ceil() + COMBO_RIGHT_PADDING + 2.0
    }

    fn slot_minimum(&self, slot: InspectorSlot, window: &Window, cx: &App) -> f32 {
        let measured = |key: &str| {
            text_width(
                window,
                &self.tr(key, cx),
                small_size(cx),
                FontWeight::NORMAL,
            )
            .ceil()
        };
        let labelled = |key: &str, minimum: f32| measured(key) + LABEL_SPACING + minimum;
        match slot {
            InspectorSlot::Start => labelled("editor-start", self.time_width(window, cx)),
            InspectorSlot::End => labelled("editor-end", self.time_width(window, cx)),
            InspectorSlot::Duration => labelled("editor-duration", self.time_width(window, cx)),
            InspectorSlot::Style => labelled("editor-style", STYLE_MINIMUM + BOX_SPACING + TOOL),
            InspectorSlot::Actor => labelled("editor-actor", VALUE_BOX_MINIMUM),
            InspectorSlot::Effect => labelled("editor-effect", VALUE_BOX_MINIMUM),
            InspectorSlot::Layer => labelled("editor-layer", LAYER_MINIMUM),
            InspectorSlot::Comment => measured("editor-comment") + CHECK_INDICATOR + CHECK_SPACING,
            InspectorSlot::Speaker => labelled("grid-speaker", VALUE_BOX_MINIMUM),
            InspectorSlot::Status => labelled("grid-status", self.status_minimum(window, cx)),
            InspectorSlot::Forced => measured("grid-forced") + CHECK_INDICATOR + CHECK_SPACING,
            InspectorSlot::Sound => {
                measured("grid-sound-description") + CHECK_INDICATOR + CHECK_SPACING
            }
            InspectorSlot::Margins => {
                labelled("editor-margins", 3.0 * MARGIN_MINIMUM + 2.0 * BOX_SPACING)
            }
        }
    }

    pub(super) fn measure_slots(&self, window: &Window, cx: &App) -> Vec<(InspectorSlot, f32)> {
        [
            InspectorSlot::Start,
            InspectorSlot::End,
            InspectorSlot::Duration,
            InspectorSlot::Style,
            InspectorSlot::Comment,
            InspectorSlot::Layer,
            InspectorSlot::Actor,
            InspectorSlot::Effect,
            InspectorSlot::Margins,
            InspectorSlot::Speaker,
            InspectorSlot::Status,
            InspectorSlot::Forced,
            InspectorSlot::Sound,
        ]
        .into_iter()
        .map(|slot| (slot, self.slot_minimum(slot, window, cx)))
        .collect()
    }

    /// Returns the body width that puts all the fields on two rows.
    pub fn wide_width(&self) -> f32 {
        self.inspector_layout().wide_minimum + INSPECTOR_CHROME_X
    }

    /// Returns the least body height that shows the text and all the fields at `width`.
    pub fn least_height_at(&self, width: f32, window: &Window) -> f32 {
        self.height_with(self.inspector_layout_at(width).height, window)
    }

    pub(super) fn body_minimum(&self, window: &Window, cx: &App) -> Size<Pixels> {
        let row = |slots: &[InspectorSlot]| {
            slots
                .iter()
                .map(|&slot| self.slot_minimum(slot, window, cx))
                .sum::<f32>()
                + (slots.len() - 1) as f32 * SLOT_SPACING
        };
        let inspector = [
            row(&[
                InspectorSlot::Start,
                InspectorSlot::End,
                InspectorSlot::Duration,
            ]),
            row(&[InspectorSlot::Style, InspectorSlot::Actor]),
            row(&[
                InspectorSlot::Layer,
                InspectorSlot::Effect,
                InspectorSlot::Comment,
            ]),
            row(&[InspectorSlot::Margins]),
        ]
        .into_iter()
        .fold(0.0, f32::max);
        let strip = 4.0 * TOOL
            + 3.0 * STRIP_SPACING
            + 2.0 * STRIP_SPACING
            + TOOL
            + STRIP_GAP
            + self.counters_width(window, cx).ceil();
        let height = self.height_with(self.inspector_layout().height, window);
        size(px(inspector.max(strip) + 2.0 * COLUMN_MARGIN_X), px(height))
    }

    pub(super) fn least_text_rows(&self) -> f32 {
        if self.state.keeps_details() { 1.0 } else { 2.0 }
    }

    fn height_with(&self, inspector: f32, window: &Window) -> f32 {
        let shown_texts =
            usize::from(!self.original_shown()) + usize::from(self.state.translation_mode());
        let caption = if self.state.translation_mode() && !self.original_shown() {
            CAPTION_SHIFT
        } else {
            0.0
        };
        let gaps = 1 + shown_texts;
        let text_minimum = self.least_text_rows() * f32::from(window.line_height()) + TEXT_CHROME_Y;
        TOOL + shown_texts as f32 * (caption + text_minimum)
            + inspector
            + gaps as f32 * COLUMN_SPACING
    }

    fn sets_shortcut(
        &self,
        action: &str,
        click: &ClickEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        click.modifiers().shift
            && self.state.editable()
            && self.state.has_line()
            && open_button_shortcut_gesture(action, HotkeyWindow::Editor, false, window, cx)
    }

    fn mapped_tip(&self, text: &str, action: &str, cx: &App) -> SharedString {
        let hint = self
            .i18n
            .read(cx)
            .get("hotkeys-shift-click-to-set-a")
            .into_owned();
        SharedString::from(match shortcut_text(action, cx) {
            Some(key) => format!("{text} ({key})\n{hint}"),
            None => format!("{text}\n{hint}"),
        })
    }

    pub(super) fn translation_placeholder(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        match shortcut_text("EDITBOX_PASTE_ALL_TO_TRANSLATION", cx) {
            Some(keys) => {
                let mut args = hikari_i18n::FluentArgs::new();
                args.set("arg1", keys);
                i18n.runtime()
                    .format("translation-type-the-translation-pastes-the", &args)
            }
            None => i18n.get("translation-type-the-translation").into_owned(),
        }
    }

    fn tr(&self, key: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(key).into_owned())
    }

    fn counters_width(&self, window: &Window, cx: &App) -> f32 {
        let wraps_name = self.i18n.read(cx).get("grid-wraps").into_owned();
        let cps_name = self.i18n.read(cx).get("grid-cps").into_owned();
        let mut total = 0.0;
        let mut shown = 0;
        for (name, text, warning) in [
            (
                wraps_name,
                self.state.chars_text(),
                self.state.chars_warning(),
            ),
            (
                cps_name,
                self.state.cps_text(),
                self.state.cps_warning() || self.state.cps_error(),
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            shown += 1;
            let split = text.rfind('/').unwrap_or(text.len());
            let weight = if warning {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            let size = f32::from(window.text_style().font_size.to_pixels(window.rem_size()));
            total += text_width(window, &name, size, FontWeight::NORMAL)
                + 4.0
                + text_width(window, &text[..split], size, weight)
                + text_width(window, &text[split..], size, FontWeight::NORMAL);
            if warning {
                total += 12.0 + 4.0;
            }
        }
        total + COUNTER_SPACING * (shown.max(1) - 1) as f32
    }

    fn custom_button_width(&self, index: usize, window: &Window) -> f32 {
        let Some(button) = self.tag_buttons.button(index) else {
            return 0.0;
        };
        let size = f32::from(window.text_style().font_size.to_pixels(window.rem_size()));
        let content = if button.icon.is_empty() {
            text_width(window, tag_button_text(button), size, FontWeight::NORMAL)
        } else {
            16.0
        };
        content + 2.0 * TAG_BUTTON_PADDING
    }

    pub(super) fn shown_groups(
        &self,
        strip_width: f32,
        window: &Window,
        cx: &App,
    ) -> (usize, [bool; 4]) {
        let tag_group = 4.0 * TOOL + 3.0 * STRIP_SPACING;
        let active = [true, self.translation_tools(), true, true];
        let group = |widths: &[f32]| -> f32 {
            widths.iter().sum::<f32>() + (widths.len().saturating_sub(1)) as f32 * STRIP_SPACING
        };
        let mut custom = vec![RULE_WIDTH];
        for idx in 0..self.tag_buttons.count() {
            custom.push(self.custom_button_width(idx, window));
        }
        if !self.tag_buttons.is_full() {
            custom.push(TOOL);
        }
        let widths = [
            group(&[RULE_WIDTH, TOOL, TOOL, TOOL, TOOL, TOOL]),
            group(&[RULE_WIDTH, TOOL, TOOL, TOOL, RULE_WIDTH, TOOL, TOOL]),
            group(&[RULE_WIDTH, TOOL]),
            group(&custom),
        ]
        .map(|w| w + STRIP_SPACING);
        let widths: Vec<f32> = widths
            .iter()
            .zip(active)
            .map(|(w, on)| if on { *w } else { 0.0 })
            .collect();
        let ai = if self.has_ai_actions(cx) {
            TOOL + STRIP_SPACING
        } else {
            0.0
        };
        let mut room = strip_width - tag_group - STRIP_GAP - self.counters_width(window, cx) - ai;
        if widths.iter().sum::<f32>() <= room {
            return (4, active);
        }
        room -= TOOL + STRIP_SPACING;
        let mut n = 0;
        while n < widths.len() && widths[n] <= room {
            room -= widths[n];
            n += 1;
        }
        (n, active)
    }

    fn translation_tools(&self) -> bool {
        self.state.translation_mode() && !self.original_shown()
    }

    pub(super) fn render_text_slot(
        &self,
        role: EditorTextRole,
        caption: Option<SharedString>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let roles = active_theme(cx).roles;
        let input = match role {
            EditorTextRole::Original => self.original_input.clone(),
            EditorTextRole::Translation => self.translation_input.clone(),
        };
        let shift = if caption.is_some() { 8.0 } else { 0.0 };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .flex_basis(px(0.0))
            .pt(px(shift))
            .child(div().flex().flex_col().flex_grow(1.0).child(input))
            .children(caption.map(|text| {
                div()
                    .absolute()
                    .top(px(0.0))
                    .end_for(self.layout_dir.flipped(), px(6.0))
                    .px(px(4.0))
                    .bg(colour_to_rgba(roles.field()))
                    .text_color(colour_to_rgba(roles.muted()))
                    .type_role(TypeRole::SMALL, cx)
                    .line_height(px(16.0))
                    .child(text)
            }))
    }

    pub(super) fn render_messages(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let problem = self.editor_problem_text(cx);
        let attempted = self.state.attempted().to_owned();
        if problem.is_empty() && attempted.is_empty() {
            return None;
        }
        let roles = active_theme(cx).roles;
        let danger = roles.danger();
        let not_applied = if attempted.is_empty() {
            None
        } else {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", attempted.clone());
            Some(SharedString::from(
                self.i18n
                    .read(cx)
                    .runtime()
                    .format("editor-not-applied", &args),
            ))
        };
        Some(
            div()
                .id("editorMessages")
                .flex()
                .flex_row_for(self.layout_dir)
                .gap(px(6.0))
                .flex_none()
                .text_color(colour_to_rgba(danger))
                .child(
                    div().pt(px(3.0)).child(
                        IconBridge::try_global(cx)
                            .and_then(|b| {
                                b.icon_element(
                                    "notice-error",
                                    px(12.0),
                                    danger,
                                    danger,
                                    false,
                                    window,
                                )
                            })
                            .map(|i| i.into_any_element())
                            .unwrap_or_else(|| div().into_any_element()),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .flex_grow(1.0)
                        .min_w_0()
                        .when(!problem.is_empty(), |el| {
                            el.child(
                                div()
                                    .id("editorProblem")
                                    .a11y_static_text(SharedString::from(problem.clone()))
                                    .child(SharedString::from(problem.clone())),
                            )
                        })
                        .children(
                            not_applied.map(|t| div().id("editorAttempted").truncate().child(t)),
                        ),
                ),
        )
    }
}

fn wheel_notches(delta: ScrollDelta, rest: &mut f32) -> i32 {
    *rest += match delta {
        ScrollDelta::Lines(lines) => lines.y / LINES_PER_NOTCH * 120.0,
        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) * 3.0,
    };
    let notches = (*rest / 120.0).trunc();
    *rest -= notches * 120.0;
    notches as i32
}

fn tag_button_text(button: &hikari_editor_core::TagButton) -> &str {
    if button.name.is_empty() {
        &button.tag
    } else {
        &button.name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_wheel_notch_is_one_step() {
        let mut rest = 0.0;
        let mut turn = |lines: f32| wheel_notches(ScrollDelta::Lines(point(0.0, lines)), &mut rest);
        assert_eq!([turn(3.0), turn(-3.0), turn(6.0)], [1, -1, 2]);
        assert_eq!([turn(1.5), turn(1.5)], [0, 1]);
    }
}
