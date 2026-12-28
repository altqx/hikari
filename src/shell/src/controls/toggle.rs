use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, FontWeight, IntoElement, RenderOnce,
    SharedString, Stateful, TextRun, Window, accesskit, canvas, div, prelude::*, px,
};

use super::focus::{
    control_focus, is_keyboard_click, note_push_button, space_activates, space_held, tab_focused,
};
use super::style::{
    CONTROL_HEIGHT, ControlColours, INDICATOR, LABEL_SPACING, RADIUS, focus_outline, label_height,
    over, paint_check_mark, rgba, transparent, with_opacity,
};
use super::switch::{SWITCH_HEIGHT, SwitchIndicator};
use super::tooltip::with_tooltip;
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};

pub type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type IndexHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckState {
    #[default]
    Unchecked,
    Checked,
    Partial,
}

impl From<bool> for CheckState {
    fn from(checked: bool) -> Self {
        if checked {
            Self::Checked
        } else {
            Self::Unchecked
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Check,
    Radio,
    Switch,
}

/// A 16 px check box or radio button indicator 6 px in from the start, with the label 6 px after it.
#[derive(IntoElement)]
pub struct CheckBox {
    id: ElementId,
    label: SharedString,
    content: Option<AnyElement>,
    state: CheckState,
    shape: Shape,
    wrap: bool,
    zoom: f32,
    padded: bool,
    left_padding: f32,
    spacing: f32,
    bold: bool,
    disabled: bool,
    aria_label: Option<SharedString>,
    description: Option<SharedString>,
    tooltip: Option<SharedString>,
    focus: Option<FocusHandle>,
    focusable: bool,
    on_toggle: Option<ToggleHandler>,
}

pub type RadioButton = CheckBox;

impl CheckBox {
    /// The width a box labelled `label` takes on one line, for grids that share spare width by it.
    pub fn natural_width(label: &SharedString, window: &Window) -> f32 {
        let label = label_width(label, FontWeight::NORMAL, window);
        6.0 + INDICATOR + LABEL_SPACING + label + 6.0
    }

    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            content: None,
            state: CheckState::Unchecked,
            shape: Shape::Check,
            wrap: false,
            zoom: 1.0,
            padded: true,
            left_padding: 6.0,
            spacing: LABEL_SPACING,
            bold: false,
            disabled: false,
            aria_label: None,
            description: None,
            tooltip: None,
            focus: None,
            focusable: true,
            on_toggle: None,
        }
    }

    pub fn radio(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            shape: Shape::Radio,
            ..Self::new(id, label)
        }
    }

    /// qt-final's `Switch`, for a setting that applies at once.
    pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            shape: Shape::Switch,
            ..Self::new(id, label)
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.state = checked.into();
        self
    }

    /// Drawn in place of the label, which stays the control's name.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Leaves the box out of the Tab order, for a list whose rows act on it.
    pub fn no_focus(mut self) -> Self {
        self.focusable = false;
        self
    }

    /// QML's `padding: 0`, for a box without a label at the start of a row.
    pub fn no_padding(mut self) -> Self {
        self.padded = false;
        self
    }

    pub fn state(mut self, state: CheckState) -> Self {
        self.state = state;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// `Accessible.name`, where qt-final set one that differs from the shown text.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    /// Qt's `Accessible.description`; an empty one is left out.
    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        let text: SharedString = description.into();
        self.description = (!text.is_empty()).then_some(text);
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Draws the box `zoom` times its size, as on a zoomed canvas; the label keeps the size it inherits.
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    /// Breaks a label wider than the check box over several lines instead of eliding it.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Qt's `leftPadding` and `spacing`, for pages that line the indicator up with their text.
    pub fn inset(mut self, left_padding: f32, spacing: f32) -> Self {
        self.left_padding = left_padding;
        self.spacing = spacing;
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    /// Called with the new checked state; a radio button only ever reports `true`.
    pub fn on_toggle(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    fn box_indicator(
        &self,
        ring: bool,
        space_down: bool,
        group: &SharedString,
        c: &ControlColours,
    ) -> Stateful<Div> {
        let on = self.state != CheckState::Unchecked;
        let enabled = !self.disabled;
        let radio = self.shape == Shape::Radio;
        let palette = toggle_indicator_palette(on, enabled, c);
        let zoom = self.zoom;
        let indicator_size = px(INDICATOR * zoom);
        let indicator_radius = zoom * if radio { INDICATOR / 2.0 } else { RADIUS };

        let mut indicator = div()
            .id("indicator")
            .relative()
            .flex_shrink_0()
            .size(indicator_size)
            .rounded(px(indicator_radius))
            .bg(rgba(if space_down {
                palette.down_fill
            } else {
                palette.fill
            }))
            .border_1()
            .border_color(rgba(if space_down {
                palette.hover_border
            } else {
                palette.border
            }))
            .flex()
            .items_center()
            .justify_center();
        if enabled {
            let hover_fill = palette.hover_fill;
            let hover_border = palette.hover_border;
            let down_fill = palette.down_fill;
            indicator = indicator
                .group_hover(group.clone(), move |s| {
                    s.bg(rgba(hover_fill)).border_color(rgba(hover_border))
                })
                .group_active(group.clone(), move |s| {
                    s.bg(rgba(down_fill)).border_color(rgba(hover_border))
                });
        }
        if ring {
            indicator = indicator.child(focus_outline(indicator_radius, 1.0, c));
        }
        let ink_rgba = rgba(palette.ink);
        match (self.shape, self.state) {
            (Shape::Radio, CheckState::Checked) => {
                indicator.child(div().size(px(6.0 * zoom)).rounded_full().bg(ink_rgba))
            }
            (Shape::Check, CheckState::Checked) => indicator.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        paint_check_mark(window, bounds.origin, zoom, ink_rgba);
                    },
                )
                .absolute()
                .top(px(-1.0))
                .left(px(-1.0))
                .size(indicator_size),
            ),
            (Shape::Check, CheckState::Partial) => indicator.child(
                div()
                    .w(px(8.0 * zoom))
                    .h(px(2.0 * zoom))
                    .rounded_full()
                    .bg(ink_rgba),
            ),
            _ => indicator,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToggleIndicatorPalette {
    fill: hikari_theme::Colour,
    border: hikari_theme::Colour,
    hover_fill: hikari_theme::Colour,
    hover_border: hikari_theme::Colour,
    down_fill: hikari_theme::Colour,
    ink: hikari_theme::Colour,
}

fn toggle_indicator_palette(on: bool, enabled: bool, c: &ControlColours) -> ToggleIndicatorPalette {
    let fill = if on && enabled {
        c.accent
    } else if on && !c.high_contrast {
        over(with_opacity(c.disabled, 0.22), Some(c.field))
    } else {
        c.field
    };
    let border = if !enabled {
        c.disabled
    } else if on {
        c.accent
    } else {
        c.control
    };
    let hover_border = if !enabled {
        c.disabled
    } else if on && c.high_contrast {
        c.text
    } else {
        c.accent
    };
    let hover_fill = if enabled {
        over(c.hover, Some(fill))
    } else {
        fill
    };
    let down_fill = if enabled {
        over(c.pressed, Some(fill))
    } else {
        fill
    };
    let ink = if !enabled { c.disabled } else { c.on_accent };
    ToggleIndicatorPalette {
        fill,
        border,
        hover_fill,
        hover_border,
        down_fill,
        ink,
    }
}

impl RenderOnce for CheckBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let on = self.state != CheckState::Unchecked;
        let enabled = !self.disabled;
        let radio = self.shape == Shape::Radio;
        let zoom = self.zoom;
        let group: SharedString = format!("hikari-check-{:?}", self.id).into();
        let focus = (enabled && self.focusable)
            .then(|| control_focus(&self.id, self.focus.clone(), true, window, cx));
        let ring = focus.as_ref().is_some_and(|f| tab_focused(f, window, cx));
        let space = space_held(&self.id, window, cx);
        let space_down = enabled && *space.read(cx);
        let indicator = if self.shape == Shape::Switch {
            SwitchIndicator {
                on,
                enabled,
                focused: ring,
                held: space_down,
                mirrored: program_direction(cx).is_rtl(),
                group: group.clone(),
            }
            .render(&self.id, window, cx)
        } else {
            self.box_indicator(ring, space_down, &group, &c)
                .into_any_element()
        };

        let label_colour = if enabled { c.text } else { c.disabled };
        let toggled = match self.state {
            CheckState::Checked => accesskit::Toggled::True,
            CheckState::Partial => accesskit::Toggled::Mixed,
            CheckState::Unchecked => accesskit::Toggled::False,
        };
        let height = if self.shape == Shape::Switch {
            SWITCH_HEIGHT.max(label_height(window, cx)) + 12.0
        } else {
            CONTROL_HEIGHT
        };
        let mut row = div()
            .id(self.id)
            .group(group)
            .role(match self.shape {
                Shape::Check => accesskit::Role::CheckBox,
                Shape::Radio => accesskit::Role::RadioButton,
                Shape::Switch => accesskit::Role::Switch,
            })
            .aria_label(self.aria_label.unwrap_or_else(|| self.label.clone()))
            .aria_toggled(toggled)
            .when_some(self.description, |row, text| row.aria_description(text))
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .min_h(px(height * zoom))
            .gap(px(self.spacing * zoom))
            .text_color(rgba(label_colour))
            .child(indicator);
        let side = if self.padded { 6.0 } else { 0.0 };
        if self.padded {
            row = row.pl(px(self.left_padding * zoom)).pr(px(side * zoom));
        }
        if self.label.is_empty() || !self.padded {
            let alone = 2.0 * side + INDICATOR + LABEL_SPACING;
            row = row.min_w(px(alone * zoom)).justify_center();
        }
        if !self.label.is_empty() {
            let mut label = div().min_w_0();
            if self.bold {
                label = label.font_weight(FontWeight::BOLD);
            }
            let content = self
                .content
                .unwrap_or_else(|| self.label.into_any_element());
            row = row.child(if self.wrap {
                label.child(content)
            } else {
                label
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(content)
            });
        }
        if let Some(focus) = &focus {
            row = row.track_focus(focus);
        }
        if enabled && let Some(handler) = self.on_toggle {
            let next = radio || !on;
            let on_space = Rc::clone(&handler);
            row = space_activates(
                row,
                space,
                Rc::new(move |window, cx| on_space(next, window, cx)),
            )
            .on_click(move |event, window, cx| {
                if !is_keyboard_click(event) {
                    handler(next, window, cx);
                }
            });
        }
        with_tooltip(row, self.tooltip)
    }
}

/// One choice of a [`SegmentedButtons`] group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: SharedString,
    pub icon: Option<SharedString>,
    pub tip: Option<SharedString>,
    pub enabled: bool,
}

impl Segment {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            tip: None,
            enabled: true,
        }
    }

    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        self.icon = Some(role.into());
        self
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// qt-final's `SegmentedButtons`: equal-width cells in one bordered 24 px strip; the current
/// cell has the selection fill, a 2 px accent underline, and a semibold label.
#[derive(IntoElement)]
pub struct SegmentedButtons {
    id: ElementId,
    segments: Vec<Segment>,
    current: usize,
    label: SharedString,
    description: Option<SharedString>,
    height: f32,
    zoom: f32,
    disabled: bool,
    wraps_labels: bool,
    width: SegmentsWidth,
    on_activate: Option<IndexHandler>,
}

enum SegmentsWidth {
    AtLeastLabels,
    LabelsOrLess,
    Row,
}

impl SegmentedButtons {
    pub fn new(id: impl Into<ElementId>, segments: Vec<Segment>, current: usize) -> Self {
        Self {
            id: id.into(),
            segments,
            current,
            label: SharedString::default(),
            description: None,
            height: CONTROL_HEIGHT,
            zoom: 1.0,
            disabled: false,
            wraps_labels: false,
            width: SegmentsWidth::AtLeastLabels,
            on_activate: None,
        }
    }

    /// Shortens the labels where the parent is too narrow for them.
    pub fn shortens(mut self) -> Self {
        self.width = SegmentsWidth::LabelsOrLess;
        self
    }

    /// Fills the row it is in, and shortens the labels where that is too narrow for them.
    pub fn fills_row(mut self) -> Self {
        self.width = SegmentsWidth::Row;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Qt's `Accessible.description`; an empty one is left out.
    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        let text: SharedString = description.into();
        self.description = (!text.is_empty()).then_some(text);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Lets the strip get narrower than its labels, which then break over two lines.
    pub fn wraps_labels(mut self) -> Self {
        self.wraps_labels = true;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Draws the strip `zoom` times its size, as on a zoomed canvas; the labels keep the size they inherit.
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    pub fn on_activate(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_activate = Some(Rc::new(handler));
        self
    }

    pub fn least_width(&self, window: &Window) -> f32 {
        let cell = self
            .segments
            .iter()
            .map(|segment| segment_width(segment, self.zoom, window))
            .fold(0.0, f32::max);
        cell * self.segments.len() as f32 + 2.0
    }
}

impl RenderOnce for SegmentedButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let rule = if self.disabled { c.line } else { c.control };
        let count = self.segments.len();
        let zoom = self.zoom;
        let least_width = self.least_width(window);
        let corner = px(RADIUS - 1.0);
        let dir = program_direction(cx);
        let mut strip = div()
            .id(self.id.clone())
            .role(accesskit::Role::RadioGroup)
            .aria_label(self.label.clone())
            .when_some(self.description.clone(), |strip, text| {
                strip.aria_description(text)
            })
            .flex()
            .flex_row_for(dir)
            .map(|strip| {
                if self.wraps_labels {
                    strip.w_full().min_h(px(CONTROL_HEIGHT))
                } else {
                    strip.size_full()
                }
            })
            .rounded(px(RADIUS))
            .border_1()
            .border_color(rgba(rule))
            .overflow_hidden();
        let mut focused = None;
        for (index, segment) in self.segments.into_iter().enumerate() {
            let enabled = segment.enabled && !self.disabled;
            let checked = index == self.current;
            let cell_id = ElementId::from((self.id.clone(), index.to_string()));
            let focus = enabled.then(|| control_focus(&cell_id, None, true, window, cx));
            if focus.as_ref().is_some_and(|f| tab_focused(f, window, cx)) {
                focused = Some(index);
            }
            let base = if checked { Some(c.select) } else { None };
            let mut cell = div()
                .id(cell_id)
                .role(accesskit::Role::RadioButton)
                .aria_label(segment.text.clone())
                .aria_toggled(if checked {
                    accesskit::Toggled::True
                } else {
                    accesskit::Toggled::False
                })
                .relative()
                .flex_1()
                .flex_basis(px(0.0))
                .min_w_0()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .justify_center()
                .gap(px(6.0 * zoom))
                .bg(base.map_or_else(transparent, rgba))
                .text_color(rgba(if enabled { c.text } else { c.disabled }));
            cell = if self.wraps_labels {
                cell.min_w_0().py(px(3.0 * zoom))
            } else {
                cell.px(px(10.0 * zoom)).whitespace_nowrap()
            };
            let (leftmost, rightmost) = if dir.is_rtl() {
                (index + 1 == count, index == 0)
            } else {
                (index == 0, index + 1 == count)
            };
            if leftmost {
                cell = cell.rounded_l(corner);
            } else {
                cell = cell.border_l_1().border_color(rgba(rule));
            }
            if rightmost {
                cell = cell.rounded_r(corner);
            }
            if checked {
                cell = cell.font_weight(FontWeight::SEMIBOLD).child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0 * zoom))
                        .bg(rgba(c.accent)),
                );
            } else if enabled {
                let hover = with_opacity(c.raised, 0.6);
                let down = c.raised;
                cell = cell
                    .hover(move |s| s.bg(rgba(hover)))
                    .active(move |s| s.bg(rgba(down)));
            }
            if let Some(role) = &segment.icon
                && let Some(icon) =
                    super::button::icon_element(role, 16.0 * zoom, c.text, !enabled, window, cx)
            {
                cell = cell.child(div().flex_none().child(icon));
            }
            cell = if self.wraps_labels {
                cell.child(
                    div()
                        .min_w_0()
                        .text_center()
                        .line_clamp(2)
                        .child(segment.text.clone()),
                )
            } else {
                let fits = matches!(self.width, SegmentsWidth::AtLeastLabels);
                // GPUI elides by the letters' widths without kerning, so it would cut a label that fits.
                let label = div().min_w_0().when(!fits, |label| label.truncate());
                cell.child(label.child(segment.text.clone()))
            };
            if let Some(focus) = &focus {
                note_push_button(focus, window, cx);
                cell = cell.track_focus(focus);
            }
            if enabled
                && !checked
                && let Some(handler) = &self.on_activate
            {
                let handler = Rc::clone(handler);
                cell = cell.on_click(move |_, window, cx| handler(index, window, cx));
            }
            strip = strip.child(with_tooltip(cell, segment.tip));
        }
        let outline = focused.map(|focused| {
            div()
                .absolute()
                .inset(px(1.0))
                .flex()
                .flex_row_for(dir)
                .children((0..count).map(|index| {
                    let cell = div().relative().flex_1().flex_basis(px(0.0));
                    cell.when(index == focused, |d| d.child(focus_outline(0.0, 0.0, &c)))
                }))
        });
        div()
            .relative()
            .map(|frame| {
                let height = px(self.height * zoom);
                match self.wraps_labels {
                    true => frame.min_h(height).min_w_0(),
                    false => frame.h(height).map(|frame| match self.width {
                        SegmentsWidth::AtLeastLabels => frame.min_w(px(least_width)),
                        SegmentsWidth::LabelsOrLess => frame.w(px(least_width)).max_w_full(),
                        SegmentsWidth::Row => frame.w(px(least_width)).flex_grow_1().min_w_0(),
                    }),
                }
            })
            .child(strip)
            .children(outline)
    }
}

/// qt-final's cell width: the label at its wider weight, normal or semibold, plus 20, plus the
/// icon and its 6 px spacing.
fn segment_width(segment: &Segment, zoom: f32, window: &Window) -> f32 {
    let width = |weight| label_width(&segment.text, weight, window);
    let label = width(FontWeight::NORMAL).max(width(FontWeight::SEMIBOLD));
    let icon = if segment.icon.is_some() {
        16.0 + 6.0
    } else {
        0.0
    };
    label + zoom * (20.0 + icon)
}

/// The whole pixels `text` takes in the window's current text style, at `weight`.
pub(crate) fn label_width(text: &SharedString, weight: FontWeight, window: &Window) -> f32 {
    let style = window.text_style();
    let size = style.font_size.to_pixels(window.rem_size());
    let mut font = style.font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    let shaped = window
        .text_system()
        .shape_line(text.clone(), size, &[run], None);
    f32::from(shaped.width).ceil()
}

/// One tab of a [`TabBar`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub text: SharedString,
    pub icon: Option<SharedString>,
    pub enabled: bool,
}

impl Tab {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            enabled: true,
        }
    }

    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        self.icon = Some(role.into());
        self
    }
}

/// qt-final's `TabBar` and `TabButton`: 30 px tall over a 1 px rule; the current tab is
/// semibold text with a 2 px accent underline, the others muted.
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    tabs: Vec<Tab>,
    current: usize,
    label: SharedString,
    on_select: Option<IndexHandler>,
}

impl TabBar {
    pub const HEIGHT: f32 = 30.0;

    pub fn new(id: impl Into<ElementId>, tabs: Vec<Tab>, current: usize) -> Self {
        Self {
            id: id.into(),
            tabs,
            current,
            label: SharedString::default(),
            on_select: None,
        }
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mut bar = div()
            .id(self.id.clone())
            .role(accesskit::Role::TabList)
            .aria_label(self.label.clone())
            .relative()
            .flex()
            .flex_row()
            .h(px(Self::HEIGHT))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.0))
                    .bg(rgba(c.line)),
            );
        for (index, tab) in self.tabs.into_iter().enumerate() {
            let checked = index == self.current;
            let enabled = tab.enabled;
            let tab_id = ElementId::from((self.id.clone(), index.to_string()));
            let focus = enabled.then(|| control_focus(&tab_id, None, true, window, cx));
            let ring = focus.as_ref().is_some_and(|f| tab_focused(f, window, cx));
            let ink = if !enabled {
                c.disabled
            } else if checked {
                c.text
            } else {
                c.muted
            };
            let mut button = div()
                .id(tab_id)
                .role(accesskit::Role::Tab)
                .aria_label(tab.text.clone())
                .aria_selected(checked)
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .flex_1()
                .gap(px(6.0))
                .px(px(10.0))
                .h_full()
                .text_color(rgba(ink))
                .whitespace_nowrap();
            if checked {
                button = button.font_weight(FontWeight::SEMIBOLD).child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .bg(rgba(c.accent)),
                );
            }
            if enabled {
                let hover = c.hover;
                let down = c.pressed;
                button = button
                    .hover(move |s| s.bg(rgba(hover)))
                    .active(move |s| s.bg(rgba(down)));
            }
            if ring {
                button = button.child(
                    div()
                        .absolute()
                        .top(px(1.0))
                        .bottom(px(1.0))
                        .left(px(1.0))
                        .right(px(1.0))
                        .border_1()
                        .border_color(rgba(c.focus)),
                );
            }
            if let Some(role) = &tab.icon
                && let Some(icon) =
                    super::button::icon_element(role, 16.0, c.text, !enabled, window, cx)
            {
                button = button.child(icon);
            }
            button = button.child(tab.text);
            if let Some(focus) = &focus {
                button = button.track_focus(focus);
            }
            if enabled && let Some(handler) = &self.on_select {
                let handler = Rc::clone(handler);
                button = button.on_click(move |_, window, cx| handler(index, window, cx));
            }
            bar = bar.child(button);
        }
        bar
    }
}

#[cfg(test)]
mod tests {
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

    use super::*;

    #[test]
    fn toggle_indicators_keep_wcag_contrast_across_all_builtin_themes() {
        let picks = ThemePicks::default();
        for builtin in BuiltinTheme::ALL {
            let colours = ControlColours::from_theme(&builtin_resolved(builtin, &picks));
            let checked = toggle_indicator_palette(true, true, &colours);
            let unchecked = toggle_indicator_palette(false, true, &colours);
            assert!(
                checked.ink.contrast_ratio(checked.fill) >= 4.5,
                "{builtin:?}: checked indicator glyph must meet 4.5:1 against accent fill"
            );
            assert!(
                checked.fill.contrast_ratio(colours.panel) >= 3.0,
                "{builtin:?}: checked indicator fill must meet 3:1 against panel"
            );
            assert!(
                unchecked.border.contrast_ratio(colours.panel) >= 3.0,
                "{builtin:?}: unchecked indicator border must meet 3:1 against panel"
            );
            assert!(
                unchecked.hover_border.contrast_ratio(colours.panel) >= 3.0,
                "{builtin:?}: hovered unchecked indicator border must meet 3:1 against panel"
            );
            let disabled = toggle_indicator_palette(true, false, &colours);
            assert_ne!(disabled.fill, checked.fill);
        }
    }
}
