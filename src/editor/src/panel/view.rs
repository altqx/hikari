use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Bounds, ClickEvent, Div, ElementId, FontWeight, Hsla, MouseButton,
    MouseDownEvent, PathBuilder, Pixels, ScrollEvent, SharedString, Size, Stateful, TextRun,
    Window, anchored, canvas, deferred, div, point, prelude::*, px, size, svg,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{EditorTextRole, MarginSlot, TimeFieldRole};
use hikari_shell::controls::ComboPopupList;
use hikari_shell::{HotkeyWindow, LocaleDirectionExt as _, active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, IconColours, ResolvedTheme, ThemeMetrics};

use super::EditorPanel;
use crate::fields::{EditorFocusField, InspectorSlot, InspectorStep, alignment_icon_role};
use crate::tag_buttons::visual_button_indices;

pub(super) const BODY_MARGIN: f32 = 4.0;
pub(super) const COLUMN_MARGIN_X: f32 = 8.0;
const STRIP_SPACING: f32 = 2.0;
const STRIP_GAP: f32 = 8.0;
const TOOL: f32 = 24.0;
const RULE_WIDTH: f32 = 14.0;
const RULE_HEIGHT: f32 = 18.0;
const TAG_BUTTON_PADDING: f32 = 6.0;
const SLOT_SPACING: f32 = 6.0;
const LABEL_SPACING: f32 = 4.0;
const BOX_SPACING: f32 = 2.0;
const VALUE_PT: f32 = 12.0;
const MARGIN_WIDTH: f32 = 56.0;
const MARGIN_MINIMUM: f32 = 44.0;
const LAYER_WIDTH: f32 = 50.0;
const LAYER_MINIMUM: f32 = 40.0;
const STYLE_MINIMUM: f32 = 84.0;
const VALUE_BOX_MINIMUM: f32 = 44.0;
const COMBO_RIGHT_PADDING: f32 = 26.0;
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
    pub colours: [Rc<Cell<Option<Bounds<Pixels>>>>; 4],
    pub more: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub add: Rc<Cell<Option<Bounds<Pixels>>>>,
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

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.text()))
            .text_size(px(VALUE_PT))
            .max_w(px(420.0))
            .flex()
            .flex_col()
            .children(
                self.0
                    .split('\n')
                    .map(|line| div().child(SharedString::from(line.to_owned())))
                    .collect::<Vec<_>>(),
            )
    }
}

fn with_tip(el: Stateful<Div>, tip: SharedString) -> Stateful<Div> {
    if tip.is_empty() {
        return el;
    }
    el.tooltip(move |_, cx| AnyView::from(cx.new(|_| Tip(tip.clone()))))
}

pub(super) fn icon(role: &str, size: f32, enabled: bool, window: &Window, cx: &App) -> AnyElement {
    let theme = active_theme(cx);
    let colours = IconColours::from_theme(&theme);
    let (ink, accent) = if enabled {
        (colours.normal, colours.accent)
    } else {
        (colours.disabled, colours.disabled)
    };
    if let Some(img) = IconBridge::try_global(cx)
        .and_then(|bridge| bridge.icon_element(role, px(size), ink, accent, false, window))
    {
        return img.into_any_element();
    }
    svg()
        .path(format!("hikari/icons/{role}.svg"))
        .size(px(size))
        .flex_shrink_0()
        .text_color(colour_to_rgba(ink))
        .into_any_element()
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
        .when(checked && enabled, |el| {
            el.bg(colour_to_rgba(roles.select()))
        })
        .when(high_contrast && enabled && checked, |el| {
            el.border_1().border_color(colour_to_rgba(roles.accent()))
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
                s.border_1().border_color(colour_to_rgba(line))
            } else {
                s
            }
        })
        .active(move |s| s.bg(colour_to_rgba(pressed)))
}

pub(super) fn tool_button(
    id: impl Into<ElementId>,
    role: &str,
    label: SharedString,
    tip: SharedString,
    enabled: bool,
    checked: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let theme = active_theme(cx);
    let el = tool_frame(id, &theme, enabled, checked, false)
        .w(px(TOOL))
        .a11y_button(label)
        .child(icon(role, 16.0, enabled, window, cx));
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

#[derive(Clone, Copy)]
struct FieldLook {
    enabled: bool,
    focused: bool,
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
    let roles = active_theme(cx).roles;
    let border = if !look.enabled {
        roles.disabled()
    } else if look.focused || look.open {
        roles.accent()
    } else {
        roles.control()
    };
    let hover = roles.text();
    let hover_fill = look.hover_fill.then(|| roles.hover());
    let warning = roles.warning();
    div()
        .id(id)
        .relative()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(bg))
        .border_1()
        .border_color(colour_to_rgba(border))
        .when(look.enabled, |el| {
            let edged = !look.focused && !look.open;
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
}

impl EditorPanel {
    pub(super) fn time_width(&self, window: &Window) -> f32 {
        text_width(window, "0:00:00.00", VALUE_PT, FontWeight::NORMAL).ceil() + 8.0 + 8.0 + 2.0
    }

    fn slot_minimum(&self, slot: InspectorSlot, window: &Window, cx: &App) -> f32 {
        let measured =
            |key: &str| text_width(window, &self.tr(key, cx), VALUE_PT, FontWeight::NORMAL).ceil();
        let labelled = |key: &str, minimum: f32| measured(key) + LABEL_SPACING + minimum;
        match slot {
            InspectorSlot::Start => labelled("editor-start", self.time_width(window)),
            InspectorSlot::End => labelled("editor-end", self.time_width(window)),
            InspectorSlot::Duration => labelled("editor-duration", self.time_width(window)),
            InspectorSlot::Style => labelled("editor-style", STYLE_MINIMUM + BOX_SPACING + TOOL),
            InspectorSlot::Actor => labelled("editor-actor", VALUE_BOX_MINIMUM),
            InspectorSlot::Effect => labelled("editor-effect", VALUE_BOX_MINIMUM),
            InspectorSlot::Layer => labelled("editor-layer", LAYER_MINIMUM),
            InspectorSlot::Comment => measured("editor-comment") + CHECK_INDICATOR + CHECK_SPACING,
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
        ]
        .into_iter()
        .map(|slot| (slot, self.slot_minimum(slot, window, cx)))
        .collect()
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
        let shown_texts =
            usize::from(!self.hide_original) + usize::from(self.state.translation_mode());
        let caption = if self.state.translation_mode() && !self.hide_original {
            CAPTION_SHIFT
        } else {
            0.0
        };
        let gaps = 1 + shown_texts;
        let text_minimum = 2.0 * f32::from(window.line_height()) + TEXT_CHROME_Y;
        let height = TOOL
            + shown_texts as f32 * (caption + text_minimum)
            + self.inspector_layout().height
            + gaps as f32 * COLUMN_SPACING;
        size(px(inspector.max(strip) + 2.0 * COLUMN_MARGIN_X), px(height))
    }

    fn mapped_tip(&self, text: &str, action: &str, cx: &App) -> SharedString {
        let hint = self
            .i18n
            .read(cx)
            .get("hotkeys-shift-click-to-set-a")
            .into_owned();
        let key = self
            .keymap
            .display_shortcut_for(action, Some(HotkeyWindow::Editor))
            .filter(|k| !k.is_empty());
        SharedString::from(match key {
            Some(key) => format!("{text} ({key})\n{hint}"),
            None => format!("{text}\n{hint}"),
        })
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
        let ai = 0.0;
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
        self.state.translation_mode() && !self.hide_original
    }

    pub(super) fn render_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = active_theme(cx);
        let editable = self.state.editable() && self.state.has_line();
        let strip_width = (self.panel_width - 2.0 * (BODY_MARGIN + COLUMN_MARGIN_X)).max(0.0);
        let (shown, active) = self.shown_groups(strip_width, window, cx);
        let folded = |g: usize| active[g] && g >= shown;
        let any_folded = (0..4).any(folded);
        self.folded_groups = [folded(0), folded(1), folded(2), folded(3)];
        if !any_folded {
            self.folded_menu_open = false;
        }

        let mut strip = div()
            .id("tagStrip")
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .h(px(TOOL))
            .gap(px(STRIP_SPACING))
            .w_full();

        for (tag, role, key, action) in FORMAT_TAGS {
            let name = self.tr(key, cx);
            let tip = self.mapped_tip(&name, action, cx);
            strip = strip.child(
                tool_button(
                    ("tag", tag as usize),
                    role,
                    name,
                    tip,
                    editable,
                    false,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.toggle_format_tag(tag, Some(window), cx);
                })),
            );
        }

        if active[0] && shown > 0 {
            let font_name = self.tr("editor-choose-font", cx);
            let font_tip = self.mapped_tip(&font_name, "EDITBOX_CHANGE_FONT", cx);
            strip = strip.child(rule(&theme)).child(
                tool_button(
                    "changeFont",
                    "tag-font",
                    font_name,
                    font_tip,
                    editable,
                    false,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.choose_font(window, cx);
                })),
            );
            for slot in 1..=4usize {
                let name = self.tr(COLOUR_KEYS[slot - 1], cx);
                let tip = self.mapped_tip(&name, COLOUR_ACTIONS[slot - 1], cx);
                let anchor = self.anchors.colours[slot - 1].clone();
                strip = strip.child(
                    tool_button(
                        ("changeColour", slot),
                        COLOUR_ICONS[slot - 1],
                        name,
                        tip,
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .child(record_bounds(&anchor))
                    .when(editable, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_colour_dialog_with_click(slot as i32, true, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                this.open_colour_dialog_with_click(slot as i32, false, cx);
                            }),
                        )
                    }),
                );
            }
        }

        if active[1] && shown > 1 {
            strip = strip.child(rule(&theme));
            for (id, role, key, action) in [
                (
                    "pasteAllToTranslation",
                    "paste-translation",
                    "editor-paste-all",
                    "EDITBOX_PASTE_ALL_TO_TRANSLATION",
                ),
                (
                    "pasteSelectionToTranslation",
                    "paste-selection-translation",
                    "editor-paste-the-selected-text",
                    "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
                ),
                (
                    "commentOutOriginal",
                    "comment-original",
                    "editor-comment-out-original",
                    "EDITBOX_HIDE_ORIGINAL",
                ),
            ] {
                let name = self.tr(key, cx);
                let tip = self.mapped_tip(&name, action, cx);
                strip = strip.child(
                    tool_button(id, role, name, tip, editable, false, window, cx).on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.run_translation_tool(id, window, cx);
                        }),
                    ),
                );
            }
            strip = strip.child(rule(&theme));
            let unconfirmed = self.tr("translation-unconfirmed", cx);
            let unconfirmed_tip = self.tr("translation-unconfirmed-marks-the-selected-lines", cx);
            strip = strip.child(
                tool_button(
                    "notConfirmed",
                    "unconfirmed",
                    unconfirmed,
                    unconfirmed_tip,
                    editable,
                    self.state.unconfirmed(),
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_unconfirmed(cx);
                })),
            );
            let moving = self.tr("translation-tags-from-original", cx);
            let moving_tip = self.tr("translation-tags-from-original-the-translation", cx);
            strip = strip.child(
                tool_button(
                    "movingTags",
                    "moving-tags",
                    moving,
                    moving_tip,
                    true,
                    self.state.move_tags(),
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let next = !this.state.move_tags();
                    this.set_move_tags(next, Some(window), cx);
                })),
            );
        }

        if active[2] && shown > 2 {
            strip = strip
                .child(rule(&theme))
                .child(self.render_alignment(window, cx));
        }

        if active[3] && shown > 3 {
            strip = strip.child(rule(&theme));
            for idx in visual_button_indices(self.tag_buttons.count(), false) {
                let Some(button) = self.tag_buttons.button(idx) else {
                    continue;
                };
                let name = SharedString::from(
                    crate::tag_buttons::tag_button_accessible_name(button).to_owned(),
                );
                let tip_text = if !button.name.is_empty() && !button.icon.is_empty() {
                    format!("{}: {}", button.name, button.tag)
                } else {
                    button.tag.clone()
                };
                let tip = self.mapped_tip(&tip_text, &format!("EDITBOX_TAG_BUTTON{}", idx + 1), cx);
                let content: AnyElement = if button.icon.is_empty() {
                    div()
                        .text_color(colour_to_rgba(if editable {
                            theme.roles.text()
                        } else {
                            theme.roles.disabled()
                        }))
                        .child(SharedString::from(tag_button_text(button).to_owned()))
                        .into_any_element()
                } else {
                    icon(&button.icon, 16.0, editable, window, cx)
                };
                let tags = self.anchors.tags.clone();
                let el = tool_frame(("tagButton", idx), &theme, editable, false, false)
                    .px(px(TAG_BUTTON_PADDING))
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                let mut all = tags.take();
                                if all.len() <= idx {
                                    all.resize(idx + 1, bounds);
                                }
                                all[idx] = bounds;
                                tags.set(all);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .a11y_button(name)
                    .child(content)
                    .when(editable, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.trigger_tag_button(idx, Some(window), cx);
                        }))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            this.tag_popover_anchor = this.anchors.tags.take().get(idx).copied();
                            this.open_edit_tag_button_popover(idx, cx);
                        }),
                    );
                strip = strip.child(with_tip(el, tip));
            }
            if !self.tag_buttons.is_full() {
                let add = self.tr("editor-add-a-tag-button", cx);
                strip = strip.child(
                    tool_button(
                        "addTagButton",
                        "add",
                        add.clone(),
                        add,
                        true,
                        false,
                        window,
                        cx,
                    )
                    .child(record_bounds(&self.anchors.add))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.tag_popover_anchor = this.anchors.add.get();
                        this.open_add_tag_button_popover(cx);
                    })),
                );
            }
        }

        if any_folded {
            let more = self.tr("workspace-more-options", cx);
            let anchor = self.anchors.more.clone();
            strip = strip.child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        tool_button(
                            "tagStripMore",
                            "menu-more",
                            more.clone(),
                            more,
                            true,
                            self.folded_menu_open,
                            window,
                            cx,
                        )
                        .child(record_bounds(&anchor))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.folded_menu_open = !this.folded_menu_open;
                                cx.notify();
                            },
                        )),
                    )
                    .when(self.folded_menu_open, |el| {
                        el.child(self.render_more_menu(window, cx))
                    }),
            );
        }

        strip
            .child(div().flex_grow(1.0).min_w(px(STRIP_GAP)))
            .child(self.render_counters(window, cx))
    }

    fn run_translation_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "pasteAllToTranslation" => {
                self.paste_all_to_translation(cx);
            }
            "pasteSelectionToTranslation" => {
                self.paste_selection_to_translation(Some(window), cx);
            }
            _ => {
                self.comment_out_original(cx);
            }
        }
    }

    fn choose_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let role = self.active_role;
        let (start, end) = {
            let r = self.input_for(role).read(cx).selected_range_utf16();
            (r.start, r.end)
        };
        let args = serde_json::json!({
            "start": start,
            "end": end,
            "tagsHidden": !self.state.show_tags(),
        });
        cx.defer_in(window, move |_, window, cx| {
            let _ = hikari_shell::CommandRegistry::dispatch_global(
                "EDITBOX_CHANGE_FONT",
                &args,
                Some(window),
                cx,
            );
        });
    }

    fn render_counters(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let i18n = self.i18n.read(cx);
        let limits = self.state.reading_limits();
        let mut row = div()
            .id("lineCounters")
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .gap(px(COUNTER_SPACING));
        let wraps_tip = {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", limits.line_length);
            args.set("count", limits.max_lines);
            i18n.runtime()
                .format("editor-number-of-characters-in-each", &args)
        };
        let cps_tip = {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", limits.cps_warning);
            i18n.runtime()
                .format("editor-characters-per-second-keep-it", &args)
        };
        for (id, name, text, warning, error, tip) in [
            (
                "charsCounter",
                i18n.get("grid-wraps").into_owned(),
                self.state.chars_text(),
                self.state.chars_warning(),
                false,
                wraps_tip,
            ),
            (
                "cpsCounter",
                i18n.get("grid-cps").into_owned(),
                self.state.cps_text(),
                self.state.cps_warning() || self.state.cps_error(),
                self.state.cps_error(),
                cps_tip,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            let split = text.rfind('/').unwrap_or(text.len());
            let tone = if error {
                roles.danger()
            } else {
                roles.warning()
            };
            let value = SharedString::from(text[..split].to_owned());
            let limit = SharedString::from(text[split..].to_owned());
            let a11y = SharedString::from(format!("{name} {text}"));
            let counter = div()
                .id(id)
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .gap(px(4.0))
                .a11y_static_text(a11y)
                .when(warning, |el| {
                    el.child(
                        IconBridge::try_global(cx)
                            .and_then(|b| {
                                b.icon_element(
                                    "notice-warning",
                                    px(12.0),
                                    tone,
                                    tone,
                                    false,
                                    window,
                                )
                            })
                            .map(|i| i.into_any_element())
                            .unwrap_or_else(|| div().into_any_element()),
                    )
                })
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(self.layout_dir)
                        .child(
                            div()
                                .text_color(colour_to_rgba(if warning {
                                    tone
                                } else {
                                    roles.text()
                                }))
                                .when(warning, |el| el.font_weight(FontWeight::BOLD))
                                .child(value),
                        )
                        .child(div().text_color(colour_to_rgba(roles.muted())).child(limit)),
                );
            row = row.child(with_tip(counter, SharedString::from(tip)));
        }
        row
    }

    fn render_alignment(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let mixed = self.state.alignment_mixed();
        let current = if mixed || self.state.alignment_index().is_none() {
            0
        } else {
            self.state.alignment()
        };
        let role = alignment_icon_role(current, mixed);
        let label = self.tr("editor-text-position", cx);
        let tip = if self.alignment_popover.open {
            SharedString::default()
        } else {
            SharedString::from(self.alignment_tooltip(cx))
        };
        let open = self.alignment_popover.open;
        let button = tool_frame("alignmentChoice", &theme, enabled, false, open)
            .w(px(TOOL))
            .a11y_button(label)
            .child(icon(&role, 16.0, enabled, window, cx))
            .when(enabled, |el| {
                el.on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if this.alignment_popover.open {
                        this.close_alignment_popover(cx);
                    } else {
                        this.open_alignment_popover(!event.is_keyboard(), cx);
                    }
                }))
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    this.alignment_button_hovered = *hovered;
                    this.schedule_alignment_hover(window, cx);
                }))
            });
        div()
            .relative()
            .flex_none()
            .child(with_tip(button, tip))
            .when(open, |el| el.child(self.render_alignment_grid(window, cx)))
    }

    fn schedule_alignment_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opening = !self.alignment_popover.open && self.alignment_button_hovered;
        let closing = self.alignment_popover.open
            && self.alignment_popover.opened_by_hover
            && !self.alignment_button_hovered
            && !self.alignment_grid_hovered;
        if !opening && !closing {
            self.alignment_hover_task = None;
            return;
        }
        let delay = if opening { 400 } else { 300 };
        self.alignment_hover_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |this, cx| {
                if opening && this.alignment_button_hovered && !this.alignment_popover.open {
                    this.open_alignment_popover(true, cx);
                } else if !opening && !this.alignment_button_hovered && !this.alignment_grid_hovered
                {
                    this.leave_alignment_hover(cx);
                }
            });
        }));
    }

    fn render_alignment_grid(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let i18n = self.i18n.read(cx).runtime();
        let current = if self.state.alignment_mixed() {
            0
        } else {
            self.state.alignment()
        };
        let keyed = !self.alignment_popover.opened_by_hover;
        let mut grid = div().flex().flex_col().gap(px(2.0));
        for row in [[7, 8, 9], [4, 5, 6], [1, 2, 3]] {
            let mut line = div().flex().flex_row_for(self.layout_dir).gap(px(2.0));
            for n in row {
                let name = SharedString::from(crate::fields::alignment_tooltip(&i18n, n, false));
                let checked = n == current;
                let ring = keyed && n == self.alignment_popover.highlighted;
                let cell = tool_frame(("alignmentCell", n as usize), &theme, true, checked, false)
                    .w(px(TOOL))
                    .a11y_button(name.clone())
                    .when(ring, |el| {
                        el.border_1().border_color(colour_to_rgba(roles.focus()))
                    })
                    .child(icon(&format!("alignment-{n}"), 16.0, true, window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.click_alignment_cell(n, Some(window), cx);
                    }));
                line = line.child(with_tip(cell, name));
            }
            grid = grid.child(line);
        }
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("alignmentGrid")
                    .mt(px(TOOL))
                    .ml(px((TOOL - (3.0 * TOOL + 2.0 * 2.0 + 2.0 * 4.0 + 2.0)) / 2.0))
                    .p(px(4.0))
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .shadow_md()
                    .occlude()
                    .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                        this.alignment_grid_hovered = *hovered;
                        this.schedule_alignment_hover(window, cx);
                    }))
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        if !this.alignment_button_hovered {
                            this.close_alignment_popover(cx);
                        }
                    }))
                    .child(grid),
            ),
        )
        .with_priority(1)
    }

    fn render_more_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let editable = self.state.editable() && self.state.has_line();
        let [look, translation, align, custom] = self.folded_groups;
        let mut menu = div().flex().flex_col().py(px(4.0)).min_w(px(220.0));
        let item = |id: ElementId,
                    role: &str,
                    text: SharedString,
                    keys: Option<String>,
                    enabled: bool,
                    checked: bool,
                    window: &Window,
                    cx: &App| {
            div()
                .id(id)
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(8.0))
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .gap(px(8.0))
                .when(checked, |el| el.bg(colour_to_rgba(roles.select())))
                .when(enabled, |el| {
                    el.hover(|s| s.bg(colour_to_rgba(roles.hover())))
                })
                .text_color(colour_to_rgba(if enabled {
                    roles.text()
                } else {
                    roles.disabled()
                }))
                .a11y_menu_item(
                    text.clone(),
                    keys.clone().map(SharedString::from),
                    checked.then_some(true),
                    !enabled,
                )
                .child(icon(role, 16.0, enabled, window, cx))
                .child(div().flex_grow(1.0).child(text))
                .children(keys.map(|k| {
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(k))
                }))
        };
        let separator = || {
            div()
                .my(px(4.0))
                .h(px(1.0))
                .bg(colour_to_rgba(roles.line()))
        };
        let keys = |action: &str| {
            self.keymap
                .display_shortcut_for(action, Some(HotkeyWindow::Editor))
        };
        if look {
            menu = menu.child(
                item(
                    "foldedFont".into(),
                    "tag-font",
                    self.tr("editor-choose-font", cx),
                    keys("EDITBOX_CHANGE_FONT"),
                    editable,
                    false,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.folded_menu_open = false;
                    this.choose_font(window, cx);
                })),
            );
            for slot in 1..=4usize {
                menu = menu.child(
                    item(
                        ("foldedColour", slot).into(),
                        COLOUR_ICONS[slot - 1],
                        self.tr(COLOUR_KEYS[slot - 1], cx),
                        keys(COLOUR_ACTIONS[slot - 1]),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.folded_menu_open = false;
                            this.open_colour_dialog_with_click(slot as i32, true, cx);
                        },
                    )),
                );
            }
            if translation || align || custom {
                menu = menu.child(separator());
            }
        }
        if translation {
            for (id, role, key, action) in [
                (
                    "pasteAllToTranslation",
                    "paste-translation",
                    "editor-paste-all",
                    "EDITBOX_PASTE_ALL_TO_TRANSLATION",
                ),
                (
                    "pasteSelectionToTranslation",
                    "paste-selection-translation",
                    "editor-paste-the-selected-text",
                    "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
                ),
                (
                    "commentOutOriginal",
                    "comment-original",
                    "editor-comment-out-original",
                    "EDITBOX_HIDE_ORIGINAL",
                ),
            ] {
                menu = menu.child(
                    item(
                        id.into(),
                        role,
                        self.tr(key, cx),
                        keys(action),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            this.run_translation_tool(id, window, cx);
                        },
                    )),
                );
            }
            menu = menu
                .child(
                    item(
                        "foldedNotConfirmed".into(),
                        "unconfirmed",
                        self.tr("translation-unconfirmed", cx),
                        None,
                        editable,
                        self.state.unconfirmed(),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.folded_menu_open = false;
                        this.toggle_unconfirmed(cx);
                    })),
                )
                .child(
                    item(
                        "foldedMovingTags".into(),
                        "moving-tags",
                        self.tr("translation-tags-from-original", cx),
                        None,
                        true,
                        self.state.move_tags(),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            let next = !this.state.move_tags();
                            this.set_move_tags(next, Some(window), cx);
                        },
                    )),
                );
            if align || custom {
                menu = menu.child(separator());
            }
        }
        if align {
            let enabled = editable && self.state.ass_fields();
            let current = if self.state.alignment_mixed() {
                0
            } else {
                self.state.alignment()
            };
            let i18n = self.i18n.read(cx).runtime();
            for n in [7, 8, 9, 4, 5, 6, 1, 2, 3] {
                let name = SharedString::from(crate::fields::alignment_tooltip(&i18n, n, false));
                menu = menu.child(
                    item(
                        ("foldedAlignment", n as usize).into(),
                        &format!("alignment-{n}"),
                        name,
                        None,
                        enabled,
                        n == current,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            this.click_alignment_cell(n, Some(window), cx);
                        },
                    )),
                );
            }
            if custom {
                menu = menu.child(separator());
            }
        }
        if custom {
            for idx in 0..self.tag_buttons.count() {
                let Some(button) = self.tag_buttons.button(idx) else {
                    continue;
                };
                let text = SharedString::from(if button.name.is_empty() {
                    button.tag.clone()
                } else {
                    button.name.clone()
                });
                let role = button.icon.clone();
                menu = menu.child(
                    item(
                        ("foldedTagButton", idx).into(),
                        &role,
                        text,
                        keys(&format!("EDITBOX_TAG_BUTTON{}", idx + 1)),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.trigger_folded_tag_button(idx, Some(window), cx);
                        },
                    )),
                );
            }
            if !self.tag_buttons.is_full() {
                menu = menu.child(
                    item(
                        "foldedAddTagButton".into(),
                        "add",
                        self.tr("editor-add-a-tag-button", cx),
                        None,
                        true,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.folded_menu_open = false;
                        this.tag_popover_anchor = this.anchors.more.get();
                        this.open_add_tag_button_popover(cx);
                    })),
                );
            }
        }
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("tagStripMoreMenu")
                    .mt(px(TOOL))
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .shadow_md()
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.folded_menu_open = false;
                        cx.notify();
                    }))
                    .child(menu),
            ),
        )
        .with_priority(1)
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
                    .left(px(6.0))
                    .px(px(4.0))
                    .bg(colour_to_rgba(roles.field()))
                    .text_color(colour_to_rgba(roles.muted()))
                    .text_size(px(VALUE_PT))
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

    fn label(&self, key: &str, cx: &App) -> impl IntoElement + use<> {
        let roles = active_theme(cx).roles;
        div()
            .flex_none()
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(roles.muted()))
            .child(self.tr(key, cx))
    }

    fn slot(&self, key: Option<&str>, id: &'static str, cx: &App) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_row_for(self.layout_dir)
            .items_center()
            .gap(px(LABEL_SPACING))
            .children(key.map(|k| self.label(k, cx)))
    }

    fn time_box(
        &self,
        role: TimeFieldRole,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable()
            && self.state.has_line()
            && (role == TimeFieldRole::Start || self.state.has_end());
        let input = self.time_inputs[role as usize].clone();
        let focused = input.read(cx).is_focused(window);
        let pending = self.field_pending(field);
        let warning = match role {
            TimeFieldRole::Start => self.state.start_warning(),
            TimeFieldRole::End => self.state.end_warning(),
            TimeFieldRole::Duration => self.state.duration_warning(),
        };
        let ink = if !enabled {
            roles.disabled()
        } else if warning || pending {
            roles.warning()
        } else {
            roles.text()
        };
        let look = FieldLook {
            enabled,
            focused,
            open: false,
            pending,
            hover_fill: false,
        };
        let tip = SharedString::from(self.field_tooltip(field, cx));
        let el = field_background(field.name(), look, roles.field(), cx)
            .px(px(8.0))
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(ink))
            .child(input)
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.wheel_on_time(role, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let column = this.time_inputs[role as usize]
                        .read(cx)
                        .utf16_at_window_point(event.position);
                    this.right_press_time_field(
                        role,
                        column,
                        f32::from(event.position.x) as i32,
                        f32::from(event.position.y) as i32,
                        cx,
                    );
                    this.time_inputs[role as usize].update(cx, |i, cx| i.focus(window, cx));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Right) {
                        this.right_move_time_field(
                            role,
                            f32::from(event.position.x) as i32,
                            f32::from(event.position.y) as i32,
                            cx,
                        );
                        this.mirror_field_inputs(window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, _: &gpui::MouseUpEvent, _, cx| {
                    this.right_release_time_field(role, cx);
                }),
            );
        with_tip(el, tip)
    }

    fn wheel_on_time(
        &mut self,
        role: TimeFieldRole,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notches = wheel_notches(event, &mut self.wheel_rest);
        if notches == 0 {
            return;
        }
        let column = self.time_inputs[role as usize]
            .read(cx)
            .utf16_at_window_point(event.position);
        self.wheel_time_field(role, column, notches, cx);
        self.mirror_field_inputs(window, cx);
        cx.stop_propagation();
    }

    fn number_box(
        &self,
        n: usize,
        field: EditorFocusField,
        icon_role: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let input = self.number_inputs[n].clone();
        let focused = input.read(cx).is_focused(window);
        let pending = self.field_pending(field);
        let slot = match field {
            EditorFocusField::MarginLeft => Some(MarginSlot::Left),
            EditorFocusField::MarginRight => Some(MarginSlot::Right),
            EditorFocusField::MarginVertical => Some(MarginSlot::Vertical),
            _ => None,
        };
        let hint = slot
            .filter(|s| self.margin_hint_visible(*s))
            .map(|s| SharedString::from(self.margin_hint(s).to_owned()));
        let ink = if !enabled {
            roles.disabled()
        } else if hint.is_some() {
            Colour::from_rgba(0, 0, 0, 0)
        } else if pending {
            roles.warning()
        } else {
            roles.text()
        };
        let look = FieldLook {
            enabled,
            focused,
            open: false,
            pending,
            hover_fill: false,
        };
        let tip = SharedString::from(self.field_tooltip(field, cx));
        let (left, right) = if icon_role.is_some() {
            (4.0 + 16.0 + 2.0, 4.0)
        } else {
            (8.0, 8.0)
        };
        let el = field_background(field.name(), look, roles.field(), cx)
            .pl(px(left))
            .pr(px(right))
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(ink))
            .children(icon_role.map(|role| {
                div()
                    .absolute()
                    .left(px(3.0))
                    .top(px(3.0))
                    .child(icon(role, 16.0, enabled, window, cx))
            }))
            .child(input)
            .children(hint.map(|h| {
                div()
                    .absolute()
                    .left(px(left - 1.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .items_center()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(h)
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                let notches = wheel_notches(event, &mut this.wheel_rest);
                if notches != 0 {
                    this.wheel_number_field(n, notches, cx);
                    this.mirror_field_inputs(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.right_press_number_field(
                        n,
                        f32::from(event.position.x) as i32,
                        f32::from(event.position.y) as i32,
                        cx,
                    );
                    this.number_inputs[n].update(cx, |i, cx| i.focus(window, cx));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Right) {
                        this.right_move_number_field(
                            n,
                            f32::from(event.position.x) as i32,
                            f32::from(event.position.y) as i32,
                            cx,
                        );
                        this.mirror_field_inputs(window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, _: &gpui::MouseUpEvent, _, cx| {
                    this.right_release_number_field(n, cx);
                }),
            );
        with_tip(el, tip)
    }

    fn style_combo(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let focused = self.focused_field == EditorFocusField::StyleChoice
            && self.controls_focus.is_focused(window);
        let look = FieldLook {
            enabled,
            focused: false,
            open: self.open_dropdown == Some(EditorFocusField::StyleChoice),
            pending: false,
            hover_fill: true,
        };
        let label = self.tr("editor-style", cx);
        let tip = self.tr("editor-line-style", cx);
        let value = SharedString::from(self.state.style().to_owned());
        let anchor = self.anchors.style.clone();
        let el = field_background("styleChoice", look, roles.raised(), cx)
            .flex_grow(1.0)
            .min_w(px(STYLE_MINIMUM))
            .map(|el| {
                if self.layout_dir.is_rtl() {
                    el.pl(px(COMBO_RIGHT_PADDING)).pr(px(8.0))
                } else {
                    el.pl(px(8.0)).pr(px(COMBO_RIGHT_PADDING))
                }
            })
            .flex()
            .items_center()
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .a11y_combobox(label, value.clone(), false)
            .when(focused, |el| el.child(focus_ring(roles.focus())))
            .child(div().truncate().child(value))
            .child(
                div()
                    .absolute()
                    .map(|el| {
                        if self.layout_dir.is_rtl() {
                            el.left(px(8.0))
                        } else {
                            el.right(px(8.0))
                        }
                    })
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .items_center()
                    .child(chevron(if enabled {
                        roles.muted()
                    } else {
                        roles.disabled()
                    })),
            )
            .child(record_field_bounds(&anchor))
            .when(enabled, |el| {
                el.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.focused_field = EditorFocusField::StyleChoice;
                    this.open_list(EditorFocusField::StyleChoice, cx);
                }))
            });
        if self.open_dropdown == Some(EditorFocusField::StyleChoice) {
            return el;
        }
        with_tip(el, tip)
    }

    fn value_box(
        &self,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let (input, anchor, tip_key) = match field {
            EditorFocusField::Actor => (
                self.actor_input.clone(),
                self.anchors.actor.clone(),
                "editor-line-actor-label-does-not",
            ),
            _ => (
                self.effect_input.clone(),
                self.anchors.effect.clone(),
                "editor-line-effect-used-to-mark",
            ),
        };
        let focused = input.read(cx).is_focused(window);
        let open = self.open_dropdown == Some(field);
        let look = FieldLook {
            enabled,
            focused,
            open,
            pending: false,
            hover_fill: false,
        };
        let el = field_background(field.name(), look, roles.field(), cx)
            .flex_grow(1.0)
            .min_w(px(VALUE_BOX_MINIMUM))
            .map(|el| {
                if self.layout_dir.is_rtl() {
                    el.pl(px(COMBO_RIGHT_PADDING)).pr(px(8.0))
                } else {
                    el.pl(px(8.0)).pr(px(COMBO_RIGHT_PADDING))
                }
            })
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .child(input)
            .child(record_field_bounds(&anchor))
            .child(
                div()
                    .id(SharedString::from(format!("{}Chevron", field.name())))
                    .absolute()
                    .map(|el| {
                        if self.layout_dir.is_rtl() {
                            el.left(px(0.0))
                        } else {
                            el.right(px(0.0))
                        }
                    })
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .w(px(COMBO_RIGHT_PADDING))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(chevron(if enabled {
                        roles.muted()
                    } else {
                        roles.disabled()
                    }))
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_list(field, cx);
                        }))
                    }),
            );
        if open {
            return el;
        }
        with_tip(el, self.tr(tip_key, cx))
    }

    fn comment_box(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let on = self.state.comment();
        let focused = self.focused_field == EditorFocusField::Comment
            && self.controls_focus.is_focused(window);
        let fill = if on && enabled {
            roles.accent()
        } else {
            roles.field()
        };
        let border = if !enabled {
            roles.disabled()
        } else if on {
            roles.accent()
        } else {
            roles.control()
        };
        let ink = if enabled {
            roles.on_accent()
        } else {
            roles.disabled()
        };
        let label = self.tr("editor-comment", cx);
        let tip = self.tr("editor-sets-the-line-as-a", cx);
        let hover = roles.hover();
        let indicator = div()
            .relative()
            .flex_none()
            .size(px(14.0))
            .rounded(px(3.0))
            .bg(colour_to_rgba(fill))
            .border_1()
            .border_color(colour_to_rgba(border))
            .when(on, |el| el.child(check_mark(ink)))
            .when(focused, |el| el.child(focus_ring(roles.focus())));
        let el = div()
            .id("commentBox")
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .text_size(px(VALUE_PT))
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .a11y_checkbox(label.clone(), on)
            .child(indicator)
            .child(label)
            .when(enabled, |el| {
                el.group("commentBox")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.focused_field = EditorFocusField::Comment;
                        window.focus(&this.controls_focus, cx);
                        this.toggle_comment(cx);
                    }))
                    .hover(move |s| s.text_color(colour_to_rgba(roles.text())))
                    .active(move |s| s.text_color(colour_to_rgba(hover)))
            });
        with_tip(el, tip)
    }

    pub(super) fn render_inspector(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let layout = self.inspector_layout();
        let wide = layout.step == InspectorStep::Wide;
        let editable = self.state.editable() && self.state.has_line();

        let start = self.slot(Some("editor-start"), "startSlot", cx).child(
            self.time_box(TimeFieldRole::Start, EditorFocusField::Start, window, cx)
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let end = self.slot(Some("editor-end"), "endSlot", cx).child(
            self.time_box(TimeFieldRole::End, EditorFocusField::End, window, cx)
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let duration = self
            .slot(Some("editor-duration"), "durationSlot", cx)
            .child(
                self.time_box(
                    TimeFieldRole::Duration,
                    EditorFocusField::Duration,
                    window,
                    cx,
                )
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
            );
        let edit_style = self.tr("editor-edit-style", cx);
        let edit_tip = self.tr("editor-edits-the-current-line-s", cx);
        let style = self.slot(Some("editor-style"), "styleSlot", cx).child(
            div()
                .flex()
                .flex_row_for(self.layout_dir)
                .flex_grow(1.0)
                .items_center()
                .gap(px(BOX_SPACING))
                .child(self.style_combo(window, cx))
                .child(
                    tool_button(
                        "styleEditButton",
                        "edit",
                        edit_style,
                        edit_tip,
                        self.state.has_line() && self.state.ass_fields(),
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.request_edit_style(Some(window), cx);
                        },
                    )),
                ),
        );
        let actor = self
            .slot(Some("editor-actor"), "actorSlot", cx)
            .child(self.value_box(EditorFocusField::Actor, window, cx));
        let effect = self
            .slot(Some("editor-effect"), "effectSlot", cx)
            .child(self.value_box(EditorFocusField::Effect, window, cx));
        let layer = self.slot(Some("editor-layer"), "layerSlot", cx).child(
            self.number_box(0, EditorFocusField::Layer, None, window, cx)
                .min_w(px(LAYER_MINIMUM))
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let mut margins = div()
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_grow(1.0)
            .gap(px(BOX_SPACING));
        for (n, field, role) in [
            (1, EditorFocusField::MarginLeft, "margin-left"),
            (2, EditorFocusField::MarginRight, "margin-right"),
            (3, EditorFocusField::MarginVertical, "margin-vertical"),
        ] {
            margins = margins.child(
                self.number_box(n, field, Some(role), window, cx)
                    .min_w(px(MARGIN_MINIMUM))
                    .flex_grow(1.0)
                    .flex_basis(px(0.0)),
            );
        }
        let margins = self
            .slot(Some("editor-margins"), "marginsSlot", cx)
            .child(margins);
        let comment = self
            .slot(None, "commentSlot", cx)
            .child(self.comment_box(window, cx));
        let _ = editable;

        let mut slots: Vec<(InspectorSlot, Stateful<Div>)> = vec![
            (InspectorSlot::Start, start),
            (InspectorSlot::End, end),
            (InspectorSlot::Duration, duration),
            (InspectorSlot::Style, style),
            (InspectorSlot::Actor, actor),
            (InspectorSlot::Effect, effect),
            (InspectorSlot::Layer, layer),
            (InspectorSlot::Margins, margins),
            (InspectorSlot::Comment, comment),
        ];
        let max_row = layout.placements.iter().map(|p| p.row).max().unwrap_or(0);
        let row_width = (self.panel_width - 2.0 * (BODY_MARGIN + COLUMN_MARGIN_X)).max(0.0);
        let mut column = div()
            .id("lineInspector")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.0));
        for row in 0..=max_row {
            let mut placed: Vec<_> = layout.placements.iter().filter(|p| p.row == row).collect();
            placed.sort_by(|a, b| a.x.total_cmp(&b.x));
            let sizes: Vec<SlotSize> = placed
                .iter()
                .map(|p| self.slot_size(p.slot, wide, window, cx))
                .collect();
            let widths = distribute_row(row_width, &sizes);
            let mut line = div()
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .w_full()
                .gap(px(SLOT_SPACING));
            for ((p, width), size) in placed.into_iter().zip(widths).zip(sizes) {
                let Some(pos) = slots.iter().position(|(s, _)| *s == p.slot) else {
                    continue;
                };
                let (_, el) = slots.remove(pos);
                line = line.child(
                    el.flex_grow(0.0)
                        .flex_shrink(1.0)
                        .flex_basis(px(width))
                        .min_w(px(size.minimum)),
                );
            }
            column = column.child(line);
        }
        column
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SlotSize {
    minimum: f32,
    preferred: f32,
    stretch: f32,
}

fn distribute_row(available: f32, sizes: &[SlotSize]) -> Vec<f32> {
    let gaps = sizes.len().saturating_sub(1) as f32 * SLOT_SPACING;
    let room = (available - gaps).max(0.0);
    let minimum: f32 = sizes.iter().map(|s| s.minimum).sum();
    let preferred: f32 = sizes.iter().map(|s| s.preferred).sum();
    if room <= minimum {
        return sizes.iter().map(|s| s.minimum).collect();
    }
    if room <= preferred {
        let share = (room - minimum) / (preferred - minimum).max(f32::EPSILON);
        return sizes
            .iter()
            .map(|s| s.minimum + (s.preferred - s.minimum) * share)
            .collect();
    }
    let stretch: f32 = sizes.iter().map(|s| s.stretch).sum();
    sizes
        .iter()
        .map(|s| {
            if stretch > 0.0 {
                s.preferred + (room - preferred) * s.stretch / stretch
            } else {
                s.preferred
            }
        })
        .collect()
}

impl EditorPanel {
    fn slot_size(&self, slot: InspectorSlot, wide: bool, window: &Window, cx: &App) -> SlotSize {
        let minimum = self.slot_minimum(slot, window, cx);
        let label = |key: &str| {
            text_width(window, &self.tr(key, cx), VALUE_PT, FontWeight::NORMAL).ceil()
                + LABEL_SPACING
        };
        let (preferred, stretch) = match slot {
            InspectorSlot::Start | InspectorSlot::End | InspectorSlot::Duration => {
                (minimum, if wide { 0.0 } else { 1.0 })
            }
            InspectorSlot::Style => (minimum, 4.0),
            InspectorSlot::Actor | InspectorSlot::Effect => (minimum, 3.0),
            InspectorSlot::Layer => (label("editor-layer") + LAYER_WIDTH, 0.0),
            InspectorSlot::Margins => (
                label("editor-margins") + 3.0 * MARGIN_WIDTH + 2.0 * BOX_SPACING,
                if wide { 0.0 } else { 1.0 },
            ),
            InspectorSlot::Comment => (minimum, 0.0),
        };
        SlotSize {
            minimum,
            preferred: preferred.max(minimum),
            stretch,
        }
    }
}

fn focus_ring(colour: Colour) -> impl IntoElement + use<> {
    div()
        .absolute()
        .top(px(-2.0))
        .left(px(-2.0))
        .right(px(-2.0))
        .bottom(px(-2.0))
        .rounded(px(ThemeMetrics::RADIUS + 1.0))
        .border_1()
        .border_color(colour_to_rgba(colour))
}

fn wheel_notches(event: &ScrollEvent, rest: &mut f32) -> i32 {
    let dy = match event.delta {
        gpui::ScrollDelta::Lines(l) => l.y * 120.0,
        gpui::ScrollDelta::Pixels(p) => f32::from(p.y) * 3.0,
    };
    *rest += dy;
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

impl EditorPanel {
    pub(super) fn render_popovers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(list) = self.render_combo_list(cx) {
            out.push(list);
        }
        let colour = self.colour_popover.read(cx);
        if colour.is_open() {
            let slot = colour.slot().clamp(1, 4) as usize;
            let anchor = if self.folded_groups[0] {
                self.anchors.more.get()
            } else {
                self.anchors.colours[slot - 1].get()
            };
            out.push(popover_at(
                anchor,
                self.colour_popover.clone().into_any_element(),
            ));
        }
        if let Some(caret) = self.tag_list_at
            && self.state.tag_list().popup_shown()
        {
            let roles = active_theme(cx).roles;
            out.push(
                deferred(
                    anchored()
                        .position(point(caret.left(), caret.bottom() + px(5.0)))
                        .snap_to_window_with_margin(px(4.0))
                        .child(
                            div()
                                .id("lineTextTagList")
                                .occlude()
                                .p(px(1.0))
                                .bg(colour_to_rgba(roles.panel()))
                                .border_1()
                                .border_color(colour_to_rgba(roles.line()))
                                .child(self.tag_list_popup.clone()),
                        ),
                )
                .with_priority(2)
                .into_any_element(),
            );
        }
        if self.tag_button_popover.read(cx).is_open() {
            let anchor = self.tag_popover_anchor.or_else(|| self.anchors.add.get());
            out.push(popover_at(
                anchor,
                self.tag_button_popover.clone().into_any_element(),
            ));
        }
        out
    }
}

impl EditorPanel {
    fn render_combo_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.open_dropdown?;
        let anchor = match field {
            EditorFocusField::StyleChoice => self.anchors.style.get(),
            EditorFocusField::Actor => self.anchors.actor.get(),
            _ => self.anchors.effect.get(),
        }?;
        let items: Vec<SharedString> = self
            .list_items(field)
            .iter()
            .map(|item| SharedString::from(item.clone()))
            .collect();
        let pick = cx.weak_entity();
        let dismiss = cx.weak_entity();
        Some(
            ComboPopupList::new(
                ("editorComboList", field as usize),
                anchor,
                items,
                self.list_current(field),
            )
            .on_select(move |index, _, cx| {
                let _ = pick.update(cx, |this, cx| this.choose_from_list(field, index, cx));
            })
            .on_dismiss(move |window, cx| {
                let _ = dismiss.update(cx, |this, cx| {
                    this.close_dropdown();
                    this.focus_field(field, Some(window), cx);
                    cx.notify();
                });
            })
            .into_any_element(),
        )
    }
}

fn popover_at(anchor: Option<Bounds<Pixels>>, content: AnyElement) -> AnyElement {
    let at = anchor.map_or(point(px(0.0), px(0.0)), |b| b.bottom_left());
    deferred(
        anchored()
            .position(at)
            .snap_to_window_with_margin(px(4.0))
            .child(div().id("editorPopover").occlude().child(content)),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{SLOT_SPACING, SlotSize, distribute_row};

    #[test]
    fn inspector_rows_shrink_toward_minimum_then_stretch_like_qt_layouts() {
        let sizes = [
            SlotSize {
                minimum: 80.0,
                preferred: 90.0,
                stretch: 0.0,
            },
            SlotSize {
                minimum: 100.0,
                preferred: 100.0,
                stretch: 3.0,
            },
            SlotSize {
                minimum: 190.0,
                preferred: 230.0,
                stretch: 1.0,
            },
        ];
        let gaps = 2.0 * SLOT_SPACING;
        assert_eq!(
            distribute_row(300.0 + gaps, &sizes),
            vec![80.0, 100.0, 190.0]
        );
        assert_eq!(
            distribute_row(395.0 + gaps, &sizes),
            vec![85.0, 100.0, 210.0]
        );
        assert_eq!(
            distribute_row(500.0 + gaps, &sizes),
            vec![90.0, 160.0, 250.0]
        );
    }
}
