use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Anchor, AnyElement, AnyWindowHandle, App, Bounds, Context, Div, ElementId, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, IntoElement, KeyDownEvent, MouseButton,
    Pixels, Render, RenderOnce, ScrollHandle, SharedString, Size, Stateful, Subscription, Task,
    Window, accesskit, anchored, canvas, deferred, div, point, prelude::*, px, size,
};
use gpui_component::Sizable as _;
use gpui_component::input::{
    Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::Tier;
use hikari_theme::{Colour, UiFont, UiFontStyled as _};

use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _, program_direction};
use crate::list_window::{ListPlace, ListWindow, widest_text};
use crate::text_menu::TextMenu;

use super::choice_list::{
    ChoiceDetail, ChoiceList, ChoiceSearch, FilteredChoiceList, choice_after, contains_choice,
    matching_editable_rows, row_position,
};
use super::focus::{control_focus, tab_focused, tab_key_focused};
use super::range::requested_number;
use super::style::{
    CONTROL_HEIGHT, ControlColours, POPUP_RADIUS, RADIUS, body_text, button_height, button_outline,
    focus_outline, highlighted_outline, label_height, offset_shadow, over, paint_chevron, rgba,
};
use super::tier_chip::TierChip;
use super::tooltip::with_tooltip;
use crate::adapters::I18nEntity;

/// The frame's border, which qt-final counts in a field's padding.
const FRAME_WIDTH: f32 = 1.0;
const COMBO_TEXT_LEFT: f32 = 11.0;
const COMBO_TEXT_RIGHT: f32 = 29.0;

/// Where a combo box's chevron goes, 8 px from the end of `face`, both drawn at `zoom`.
fn combo_chevron(face: Bounds<Pixels>, zoom: f32, dir: LayoutDirection) -> Bounds<Pixels> {
    let size = gpui::size(px(10.0 * zoom), px(5.0 * zoom));
    let inset = px(8.0 * zoom);
    let left = if dir.is_rtl() {
        face.left() + inset
    } else {
        face.right() - size.width - inset
    };
    Bounds::new(
        point(left, face.top() + (face.size.height - size.height) / 2.0),
        size,
    )
}

fn plain_row_label(text: &SharedString) -> Div {
    div().flex_1().text_align_by(text).child(text.clone())
}

fn padded_for<E: Styled>(element: E, dir: LayoutDirection, start: f32, end: f32) -> E {
    element.ps_for(dir, px(start)).pe_for(dir, px(end))
}

/// What a [`field_frame`] shows: Qt's `FieldBackground` states.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldLook {
    pub disabled: bool,
    pub editing: bool,
    pub keyboard_focus: bool,
    pub error: bool,
    pub hover_fill: Option<Colour>,
}

/// qt-final's `FieldBackground`: 24 px tall, radius 4, field colour, a control-coloured border
/// that turns text-coloured on hover and accent while editing or open.
pub fn field_frame(look: FieldLook, colours: &ControlColours) -> Div {
    let border = if look.disabled {
        colours.field_border_disabled()
    } else if look.error {
        colours.danger
    } else if look.editing {
        colours.accent
    } else {
        colours.field_border()
    };
    let mut frame = div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .h(px(CONTROL_HEIGHT))
        .min_w(px(0.0))
        .rounded(px(RADIUS))
        .bg(rgba(colours.field))
        .border_1()
        .border_color(rgba(border));
    if !look.disabled && !look.editing && !look.error {
        let hover = colours.field_border_hover();
        let fill = look.hover_fill;
        frame = frame.hover(move |s| {
            let s = s.border_color(rgba(hover));
            match fill {
                Some(fill) => s.bg(rgba(fill)),
                None => s,
            }
        });
    }
    if look.keyboard_focus {
        frame = frame.child(focus_outline(RADIUS, 1.0, colours));
    }
    frame
}

fn strong_frame(look: FieldLook, colours: &ControlColours) -> Div {
    const CORNER: f32 = 2.0;
    let strong = if look.error {
        Some(colours.danger)
    } else {
        look.editing.then_some(colours.accent)
    };
    div()
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .min_w_0()
        .rounded(px(CORNER))
        .bg(rgba(colours.field))
        .border_1()
        .border_color(rgba(strong.unwrap_or(colours.line)))
        .children(strong.map(|colour| {
            div()
                .absolute()
                .inset(px(-1.0))
                .rounded(px(CORNER))
                .border_2()
                .border_color(rgba(colour))
        }))
}

/// Horizontal placement of a [`TextField`]'s text, Qt's `horizontalAlignment`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FieldAlign {
    /// The side the text itself starts from, as Qt aligns a field that names no side.
    #[default]
    Natural,
    Centre,
    Right,
}

/// Qt's `QValidator::State` for a field's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldInput {
    /// The edit is refused.
    Invalid,
    /// Kept while typing, but not a finished value (an empty field, `"12."`).
    Intermediate,
    Acceptable,
}

/// Qt's `IntValidator { bottom; top }` for decimal text.
pub fn int_input(text: &str, bottom: i64, top: i64) -> FieldInput {
    if text.is_empty() || (text == "-" && bottom < 0) || (text == "+" && top >= 0) {
        return FieldInput::Intermediate;
    }
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return FieldInput::Invalid;
    }
    let Ok(value) = text.parse::<i64>() else {
        return FieldInput::Invalid;
    };
    if (bottom..=top).contains(&value) {
        FieldInput::Acceptable
    } else if value >= 0 {
        if value > top && -value < bottom {
            FieldInput::Invalid
        } else {
            FieldInput::Intermediate
        }
    } else if value < bottom {
        FieldInput::Invalid
    } else {
        FieldInput::Intermediate
    }
}

type InputFilter = Rc<dyn Fn(&str) -> FieldInput>;

/// qt-final's `TextField`: 8 px side padding, text and muted placeholder colours, on a
/// [`field_frame`]. Editing, selection, IME and the clipboard come from `gpui-component`.
#[derive(IntoElement)]
pub struct TextField {
    id: ElementId,
    state: Entity<InputState>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    disabled: bool,
    read_only: bool,
    error: bool,
    invalid: bool,
    align: FieldAlign,
    font: Option<(SharedString, f32)>,
    italic: bool,
    text_colour: Option<Colour>,
    filter: Option<InputFilter>,
    start_padding: f32,
    height: Option<f32>,
    end_padding: f32,
    leading: Option<(AnyElement, f32)>,
    trailing: Option<AnyElement>,
    text_menu: Option<TextMenu<InputState>>,
    strong_border: bool,
}

impl TextField {
    pub fn new(id: impl Into<ElementId>, state: &Entity<InputState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            label: None,
            description: None,
            disabled: false,
            read_only: false,
            error: false,
            invalid: false,
            align: FieldAlign::Natural,
            font: None,
            italic: false,
            text_colour: None,
            filter: None,
            start_padding: 8.0,
            height: None,
            end_padding: 8.0,
            leading: None,
            trailing: None,
            text_menu: None,
            strong_border: false,
        }
    }

    /// Puts `element` `x` px inside the field's near edge, as qt-final's filter fields do with
    /// their search icon, and starts the text `start_padding` px in.
    pub fn leading(mut self, element: impl IntoElement, x: f32, start_padding: f32) -> Self {
        self.leading = Some((element.into_any_element(), x));
        self.start_padding = start_padding;
        self
    }

    /// Puts `element` inside the field's far edge, as Qt's `DatePicker` does with its calendar button.
    pub fn trailing(mut self, element: impl IntoElement, end_padding: f32) -> Self {
        self.trailing = Some(element.into_any_element());
        self.end_padding = end_padding;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Qt's `Accessible.description`, such as the expected format; an empty one is left out.
    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        let text: SharedString = description.into();
        self.description = (!text.is_empty()).then_some(text);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Qt's `readOnly`: the text can be selected and copied, not changed.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Red text in a 2 px red border over the field, as qt-final's script dialogs draw text that
    /// isn't a number or colour.
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn align(mut self, align: FieldAlign) -> Self {
        self.align = align;
        self
    }

    pub fn centred(self, centred: bool) -> Self {
        self.align(if centred {
            FieldAlign::Centre
        } else {
            FieldAlign::Natural
        })
    }

    /// Replaces the body font, as Qt's `font:` does (`"monospace"` at 12 px in Export's Save to).
    pub fn font(mut self, family: impl Into<SharedString>, size: f32) -> Self {
        self.font = Some((family.into(), size));
        self
    }

    /// Replaces the text colour, as QML's `color:` does.
    pub fn text_colour(mut self, colour: Colour) -> Self {
        self.text_colour = Some(colour);
        self
    }

    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Refuses edits that leave the text [`FieldInput::Invalid`], as Qt's validators do, while
    /// keeping [`FieldInput::Intermediate`] text so the user can finish typing.
    pub fn filter(mut self, filter: impl Fn(&str) -> FieldInput + 'static) -> Self {
        self.filter = Some(Rc::new(filter));
        self
    }

    /// Uses `menu`, which the caller opens, and leaves the right click to the caller, as qt-final's
    /// `TimeField` does to tell a click from a drag. The Menu key still opens it.
    pub fn text_menu(mut self, menu: &TextMenu<InputState>) -> Self {
        self.text_menu = Some(menu.clone());
        self
    }

    /// The border of qt-final's Find field: 2 px while the field is edited or has an error.
    pub fn strong_border(mut self) -> Self {
        self.strong_border = true;
        self
    }

    /// Overrides the frame height, for fields qt-final sizes explicitly.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }
}

fn shown_text(state: &Entity<InputState>, cx: &App) -> SharedString {
    let state = state.read(cx);
    let typed = state.value();
    if typed.is_empty() {
        state.presentation().placeholder().clone()
    } else {
        typed
    }
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let opened_by_caller = self.text_menu.is_some();
        let menu = self
            .text_menu
            .unwrap_or_else(|| TextMenu::new(&self.state, window, cx));
        let focus = self.state.read(cx).focus_handle(cx);
        let editing = !self.disabled && focus.is_focused(window) && !menu.is_open(cx);
        let look = FieldLook {
            disabled: self.disabled,
            editing,
            keyboard_focus: editing && tab_focused(&focus, window, cx),
            error: self.error,
            hover_fill: None,
        };
        if let Some(filter) = self.filter {
            self.state.update(cx, |state, cx| {
                state.set_validator(move |text, _| filter(text) != FieldInput::Invalid, cx);
            });
        }
        let (family, size) = match self.font {
            Some((family, size)) => (Some(family), size),
            None => (None, f32::from(body_text(cx))),
        };
        let mut input = Input::new(&self.state)
            .appearance(false)
            .disabled(self.disabled)
            .readonly(self.read_only)
            .dims_disabled(false)
            .selection_colors(rgba(c.accent), rgba(c.on_accent))
            .px(px(0.0))
            .py(px(0.0))
            .h_full()
            .line_height(UiFont::label_height(cx))
            .text_size(px(size))
            .text_color(rgba(if self.disabled {
                c.disabled
            } else if self.invalid {
                c.danger
            } else {
                self.text_colour.unwrap_or(c.text)
            }));
        if let Some(family) = family {
            input = input.font_family(UiFont::resolve_family(family, cx));
        }
        if self.italic {
            input = input.italic();
        }
        input = match self.align {
            FieldAlign::Natural => input.text_align_by(&shown_text(&self.state, cx)),
            FieldAlign::Centre => input.text_center(),
            FieldAlign::Right => input.text_right(),
        };
        if let Some(label) = self.label {
            input = input.aria_label(label);
        }
        if let Some(description) = self.description {
            input = input.aria_description(description);
        }
        let mut frame = if self.strong_border {
            strong_frame(look, &c)
        } else {
            field_frame(look, &c)
        };
        if !self.disabled {
            frame = if opened_by_caller {
                menu.attach_keys(frame, cx)
            } else {
                menu.attach(frame, cx)
            };
        }
        let height = self.height.unwrap_or_else(|| button_height(window, cx));
        let mut frame = frame.id(self.id).relative().h(px(height)).child(input);
        let dir = program_direction(cx);
        frame = padded_for(
            frame,
            dir,
            self.start_padding - FRAME_WIDTH,
            self.end_padding - FRAME_WIDTH,
        );
        if self.invalid {
            frame = frame.child(
                div()
                    .absolute()
                    .inset(px(-1.0))
                    .rounded(px(1.0))
                    .border_2()
                    .border_color(rgba(c.danger)),
            );
        }
        if let Some((leading, x)) = self.leading {
            frame = frame.child(
                div()
                    .absolute()
                    .end_for(dir.flipped(), px(x - FRAME_WIDTH))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(leading),
            );
        }
        if let Some(trailing) = self.trailing {
            frame = frame.child(
                div()
                    .absolute()
                    .end_for(dir, px(2.0))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(trailing),
            );
        }
        frame
    }
}

/// What the kit keeps free right of a text area's wrapped lines; Qt keeps nothing.
pub const TEXT_AREA_WRAP_ROOM: f32 = 10.0;

/// Puts qt-final's 8 px beside `input`'s text and 6 px above and below it. The small input brings
/// 8 px and 2 px of its own.
pub fn padded_text_area(input: Textarea) -> Textarea {
    input.small().px(px(0.0)).py(px(4.0))
}

/// What fills a frame that is taller than its text: a press there puts the caret on the last line.
pub fn room_below_text(state: &Entity<TextareaState>) -> Div {
    let state = state.clone();
    div()
        .flex_1()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |press, window, cx| {
            window.prevent_default();
            state.update(cx, |state, cx| {
                let (caret, _) = state.index_for_mouse_position(press.position);
                state.set_selected_range(caret..caret, cx);
                state.focus(window, cx);
            });
        })
}

/// qt-final's `TextArea`: several lines of text on a [`field_frame`], 8 px in from the sides and
/// 6 px from the top and bottom. As tall as its state's rows unless [`Self::height`] is set.
#[derive(IntoElement)]
pub struct TextArea {
    id: ElementId,
    state: Entity<TextareaState>,
    label: Option<SharedString>,
    description: Option<SharedString>,
    disabled: bool,
    read_only: bool,
    error: bool,
    font: Option<(SharedString, f32)>,
    line_height: Option<Pixels>,
    height: Option<f32>,
    least_height: f32,
}

impl TextArea {
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextareaState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            label: None,
            description: None,
            disabled: false,
            read_only: false,
            error: false,
            font: None,
            line_height: None,
            height: None,
            least_height: 0.0,
        }
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Replaces the body font, as Qt's `font:` does.
    pub fn font(mut self, family: impl Into<SharedString>, size: f32) -> Self {
        self.font = Some((family.into(), size));
        self
    }

    pub fn line_height(mut self, height: Pixels) -> Self {
        self.line_height = Some(height);
        self
    }

    /// The frame's height; text that doesn't fit scrolls.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// The least height of a frame that grows with its text.
    pub fn least_height(mut self, height: f32) -> Self {
        self.least_height = height;
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let menu = TextMenu::new(&self.state, window, cx);
        let focus = self.state.read(cx).focus_handle(cx);
        let editing = !self.disabled && focus.is_focused(window) && !menu.is_open(cx);
        let look = FieldLook {
            disabled: self.disabled,
            editing,
            keyboard_focus: editing && tab_focused(&focus, window, cx),
            error: self.error,
            hover_fill: None,
        };
        let (family, size) = match self.font {
            Some((family, size)) => (Some(family), size),
            None => (None, f32::from(body_text(cx))),
        };
        let mut input = padded_text_area(Textarea::new(&self.state))
            .appearance(false)
            .bordered(false)
            .disabled(self.disabled)
            .readonly(self.read_only)
            .dims_disabled(false)
            .selection_colors(rgba(c.accent), rgba(c.on_accent))
            .text_size(px(size))
            .text_color(rgba(if self.disabled { c.disabled } else { c.text }));
        if let Some(family) = family {
            input = input.font_family(UiFont::resolve_family(family, cx));
        }
        if let Some(height) = self.line_height {
            input = input.line_height(height);
        }
        if let Some(label) = self.label {
            input = input.aria_label(label);
        }
        if let Some(description) = self.description {
            input = input.aria_description(description);
        }
        let mut frame = field_frame(look, &c);
        if !self.disabled {
            frame = menu.attach(frame, cx);
        }
        let frame = frame.id(self.id).items_start();
        let body = div()
            .flex_1()
            .min_w_0()
            .m(px(-FRAME_WIDTH))
            .mr(px(-FRAME_WIDTH - TEXT_AREA_WRAP_ROOM));
        match self.height {
            Some(height) => frame
                .h(px(height))
                .child(body.h(px(height)).child(input.h_full())),
            None => frame.h_auto().child(
                body.flex()
                    .flex_col()
                    .min_h(px(self.least_height))
                    .child(input)
                    .when(!self.disabled, |body| {
                        body.child(room_below_text(&self.state))
                    }),
            ),
        }
    }
}

pub type SelectHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The tier of one [`ComboBox::presets`] row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComboTier {
    /// `None` for a preset that comes with a plugin.
    pub tier: Option<Tier>,
    /// Whether the Project's preset of the same name hides this one.
    pub hidden: bool,
}

#[derive(Clone)]
struct ComboPresets {
    i18n: Entity<I18nEntity>,
    tiers: Rc<[ComboTier]>,
    show_tiers: bool,
    accent: bool,
}

impl ComboPresets {
    const ROW_HEIGHT: f32 = 30.0;
    const HEADING_HEIGHT: f32 = 22.0;

    fn heading(&self, index: usize) -> Option<&'static str> {
        let tier = self.tiers.get(index)?.tier;
        let first = index == 0 || self.tiers[index - 1].tier != tier;
        let shown = first && (self.show_tiers || tier.is_none());
        shown.then_some(match tier {
            Some(Tier::Project) => "time-shift-this-project",
            Some(Tier::Mine) => "time-shift-yours",
            None => "styles-from-plugins",
        })
    }

    fn row_height(&self, index: usize) -> f32 {
        match self.heading(index) {
            Some(_) => Self::HEADING_HEIGHT + Self::ROW_HEIGHT,
            None => Self::ROW_HEIGHT,
        }
    }

    fn text(&self, key: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(key).into_owned().into()
    }

    fn row(
        &self,
        row: Stateful<Div>,
        id: &ElementId,
        index: usize,
        name: &SharedString,
        on_accent: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let Some(&ComboTier { tier, hidden }) = self.tiers.get(index) else {
            return row.child(plain_row_label(name));
        };
        let dir = program_direction(cx);
        let heading = self.heading(index).map(|key| {
            let heading = div().absolute().top(px(6.0));
            let heading = if dir.is_rtl() {
                heading.right(px(10.0))
            } else {
                heading.left(px(10.0))
            };
            heading
                .font_weight(FontWeight::BOLD)
                .text_size(px(11.0))
                .text_color(rgba(c.muted))
                .child(self.text(key, cx))
        });
        let label = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .text_align_by(name)
            .when(hidden, |label| label.italic().text_color(rgba(c.muted)))
            .when(on_accent, |label| label.text_color(rgba(c.on_accent)))
            .child(name.clone());
        let chip = tier.filter(|_| self.show_tiers).map(|tier| {
            TierChip::new((id.clone(), format!("tier-{index}")), &self.i18n, tier)
                .disabled(hidden)
                .on_accent(on_accent)
        });
        let row = row
            .relative()
            .h(px(self.row_height(index)))
            .pt(px(self.row_height(index) - Self::ROW_HEIGHT + 4.0))
            .pb(px(6.0))
            .gap(px(8.0))
            .children(heading)
            .child(label)
            .children(chip);
        if !hidden {
            return row;
        }
        let mut args = FluentArgs::new();
        args.set("arg1", name.to_string());
        let spoken = self
            .i18n
            .read(cx)
            .format("time-shift-hidden-by-the-project-s-ac978967", &args);
        let tip = self.text("time-shift-hidden-by-the-project-s-e3b6cf8d", cx);
        with_tooltip(row.aria_label(spoken), Some(tip))
    }
}

struct ComboPopup {
    open: bool,
    bounds: Option<Bounds<Pixels>>,
    own_window: Option<ListWindow>,
}

impl ComboPopup {
    fn close_own_window(&mut self, cx: &mut App) {
        if let Some(list) = self.own_window.take() {
            list.close(cx);
        }
    }
}

/// What the list of [`ComboBox::in_own_window`] shows.
struct ComboList {
    id: ElementId,
    items: Rc<[SharedString]>,
    current: Option<usize>,
    on_select: Option<SelectHandler>,
}

impl ComboList {
    fn wanted(&self, window: &Window, cx: &App) -> Size<Pixels> {
        size(
            list_width(&self.items, window, cx),
            px(self.items.len() as f32 * ComboBox::ROW_HEIGHT + LIST_FRAME),
        )
    }

    fn open(
        self,
        face: Bounds<Pixels>,
        popup: &Entity<ComboPopup>,
        window: &Window,
        cx: &mut App,
    ) -> ListWindow {
        let wanted = self.wanted(window, cx);
        let place = ListPlace {
            face,
            wanted,
            height_at_first: wanted.height,
            gap: px(0.0),
        };
        let host = window.window_handle();
        let popup = popup.downgrade();
        ListWindow::open(
            place,
            move |_, _| ComboListWindow { list: self, host },
            move |cx| {
                let _ = popup.update(cx, |popup, _| {
                    popup.open = false;
                    popup.own_window = None;
                });
                let _ = host.update(cx, |_, window, _| window.refresh());
            },
            window,
            cx,
        )
    }
}

fn list_width(items: &[SharedString], window: &Window, cx: &App) -> Pixels {
    let text = widest_text(items, FontWeight::SEMIBOLD, window, cx);
    text + px(2.0 * LIST_ROW_PADDING + LIST_FRAME)
}

struct ComboListWindow {
    list: ComboList,
    host: AnyWindowHandle,
}

impl Render for ComboListWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ComboList {
            id,
            items,
            current,
            on_select,
        } = &self.list;
        let (host, on_select) = (self.host, on_select.clone());
        let list = ComboPopupList::new(id.clone(), Bounds::default(), Rc::clone(items), *current)
            .on_dismiss(|window, _| window.remove_window())
            .on_select(move |index, _, cx| {
                if let Some(select) = &on_select {
                    let _ = host.update(cx, |_, window, cx| select(index, window, cx));
                }
            });
        let list = ComboPopupList {
            fills_window: true,
            ..list
        };
        div().size_full().ui_font(cx).child(list)
    }
}

/// qt-final's non-editable `ComboBox`: a raised 24 px face, 8 px text inset, a 10 × 5 muted
/// chevron 8 px from the right edge, and a popup of 24 px rows that paints above everything.
#[derive(IntoElement)]
pub struct ComboBox {
    id: ElementId,
    items: Vec<SharedString>,
    current: Option<usize>,
    details: Rc<[SharedString]>,
    display_text: Option<SharedString>,
    label: SharedString,
    description: Option<SharedString>,
    min_width: f32,
    height: Option<f32>,
    zoom: f32,
    disabled: bool,
    focus: Option<FocusHandle>,
    search: Option<(Rc<[ChoiceDetail]>, ChoiceSearch)>,
    presets: Option<ComboPresets>,
    list_min_width: f32,
    list_fits_text: bool,
    in_own_window: bool,
    on_select: Option<SelectHandler>,
}

impl ComboBox {
    /// Draws the popup rows as qt-final's preset lists do. With `show_tiers` each row has a
    /// [`TierChip`] and each tier a heading; `tiers` matches the items.
    pub fn presets(
        mut self,
        i18n: &Entity<I18nEntity>,
        tiers: Vec<ComboTier>,
        show_tiers: bool,
    ) -> Self {
        self.presets = Some(ComboPresets {
            i18n: i18n.clone(),
            tiers: tiers.into(),
            show_tiers,
            accent: false,
        });
        self
    }

    /// Fills the highlighted row of [`Self::presets`] with the accent colour.
    pub fn accent_rows(mut self) -> Self {
        if let Some(presets) = &mut self.presets {
            presets.accent = true;
        }
        self
    }

    /// The open list is at least this wide, even when the face is narrower.
    pub fn list_min_width(mut self, width: f32) -> Self {
        self.list_min_width = width;
        self
    }

    /// The open list is wide enough for its longest item, even when the face is narrower.
    pub fn list_fits_text(mut self) -> Self {
        self.list_fits_text = true;
        self
    }

    /// Opens a plain list in its own window, wide enough for its longest item and not limited by
    /// the size of this one.
    pub fn in_own_window(mut self) -> Self {
        self.in_own_window = true;
        self
    }

    pub const ROW_HEIGHT: f32 = 24.0;
    /// qt-final's `FieldBackground` implicit width, the narrowest a combo box draws by default.
    pub const MIN_WIDTH: f32 = 120.0;
    /// What the face adds to the width of its text.
    pub const TEXT_MARGINS: f32 = COMBO_TEXT_LEFT + COMBO_TEXT_RIGHT;

    pub fn new(id: impl Into<ElementId>, items: Vec<SharedString>, current: Option<usize>) -> Self {
        Self {
            id: id.into(),
            items,
            current,
            details: Rc::default(),
            display_text: None,
            label: SharedString::default(),
            description: None,
            min_width: Self::MIN_WIDTH,
            height: None,
            zoom: 1.0,
            disabled: false,
            focus: None,
            search: None,
            presets: None,
            list_min_width: 0.0,
            list_fits_text: false,
            in_own_window: false,
            on_select: None,
        }
    }

    /// Gives a long list a search field and group headings. `details` has one entry per item.
    pub fn searchable(mut self, details: Vec<ChoiceDetail>, search: ChoiceSearch) -> Self {
        self.search = Some((details.into(), search));
        self
    }

    /// Muted text at the right end of each item's row in the open list.
    pub fn details(mut self, details: Vec<SharedString>) -> Self {
        self.details = details.into();
        self
    }

    /// Text on the face in place of the current item's, as qt-final's `displayText`.
    pub fn display_text(mut self, text: impl Into<SharedString>) -> Self {
        self.display_text = Some(text.into());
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

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Draws the face `zoom` times its size, as on a zoomed canvas; the text keeps the size it inherits.
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// Lets a screen reader open and close a list through `set_open`, given whether it is open.
fn popup_actions(
    face: Stateful<Div>,
    open: bool,
    set_open: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let set_open = Rc::new(set_open);
    [
        (accesskit::Action::Expand, true),
        (accesskit::Action::Collapse, false),
        (accesskit::Action::Click, !open),
    ]
    .into_iter()
    .fold(face, |face, (action, opens)| {
        let set_open = Rc::clone(&set_open);
        face.on_a11y_action(action, move |_, window, cx| {
            set_open(opens, window, cx);
            window.refresh();
        })
    })
}

fn step_index(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let from = current.map_or(if delta > 0 { -1 } else { len as isize }, |i| i as isize);
    Some((from + delta).clamp(0, len as isize - 1) as usize)
}

/// The next item after `current` that starts with the letter `ch`, going round at the end.
pub fn next_starting_with<S: AsRef<str>>(
    items: &[S],
    current: Option<usize>,
    ch: &str,
) -> Option<usize> {
    let needle = ch.to_lowercase();
    let len = items.len();
    let start = current.map_or(0, |i| i + 1);
    (0..len)
        .map(|k| (start + k) % len)
        .find(|&i| items[i].as_ref().to_lowercase().starts_with(&needle))
}

impl RenderOnce for ComboBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let enabled = !self.disabled;
        let popup =
            window.use_keyed_state(ElementId::from((self.id.clone(), "popup")), cx, |_, cx| {
                cx.on_release(ComboPopup::close_own_window).detach();
                ComboPopup {
                    open: false,
                    bounds: None,
                    own_window: None,
                }
            });
        let focus = enabled.then(|| control_focus(&self.id, self.focus.clone(), true, window, cx));
        let ring = focus.as_ref().is_some_and(|f| tab_focused(f, window, cx));
        let open = enabled && popup.read(cx).open;
        let current_text = self
            .display_text
            .or_else(|| self.current.and_then(|i| self.items.get(i).cloned()))
            .unwrap_or_default();
        let ink = if enabled { c.text } else { c.disabled };
        let chevron = rgba(if enabled { c.muted } else { c.disabled });
        let items: Rc<[SharedString]> = self.items.into();
        let current = self.current;
        let on_select = self.on_select;

        let look = FieldLook {
            disabled: !enabled,
            editing: open,
            keyboard_focus: ring,
            error: false,
            hover_fill: Some(over(c.hover, Some(c.raised))),
        };
        let recorder = popup.clone();
        let dir = program_direction(cx);
        let zoom = self.zoom;
        let height = self.height.unwrap_or_else(|| combo_box_height(window, cx));
        let mut face = padded_for(
            field_frame(look, &c),
            dir,
            COMBO_TEXT_LEFT * zoom,
            COMBO_TEXT_RIGHT * zoom,
        )
        .id(self.id.clone())
        .a11y_combobox(self.label.clone(), current_text.clone(), open)
        .when_some(self.description.clone(), |face, text| {
            face.aria_description(text)
        })
        .h(px(height * zoom))
        .min_w(px(self.min_width * zoom))
        .bg(rgba(c.raised))
        .when(
            focus.as_ref().is_some_and(|f| f.is_focused(window)),
            |face| face.child(combo_glow(&c)),
        )
        .text_color(rgba(ink))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_align_by(&current_text)
                .child(current_text),
        )
        .child(
            canvas(
                move |bounds, window, cx| {
                    recorder.update(cx, |p, cx| {
                        let moved = p.bounds.replace(bounds) != Some(bounds);
                        if moved && p.own_window.is_some() {
                            p.open = false;
                            window.defer(cx, |window, _| window.refresh());
                        }
                    });
                },
                move |bounds, _, window, _| {
                    paint_chevron(window, combo_chevron(bounds, zoom, dir), false, chevron);
                },
            )
            .absolute()
            .top(px(-1.0))
            .bottom(px(-1.0))
            .left(px(-1.0))
            .right(px(-1.0)),
        );
        if enabled {
            let down = over(c.pressed, Some(c.raised));
            face = face.active(move |s| s.bg(rgba(down)));
        }
        if let Some(focus) = &focus {
            face = face.track_focus(focus);
        }
        if enabled {
            let opened = popup.clone();
            let face_focus = focus.clone();
            face = popup_actions(face, open, move |open, window, cx| {
                opened.update(cx, |p, _| p.open = open);
                if !open && let Some(face_focus) = &face_focus {
                    window.focus(face_focus, cx);
                }
            });
            let toggler = popup.clone();
            face = face.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                toggler.update(cx, |p, cx| {
                    p.open = !p.open;
                    cx.notify();
                });
                window.refresh();
            });
            let keys = popup.clone();
            let key_items = Rc::clone(&items);
            let key_select = on_select.clone();
            face = face.on_key_down(move |event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                let len = key_items.len();
                if keys.read(cx).own_window.is_some() {
                    if ks.key == "escape" {
                        keys.update(cx, |p, _| p.open = false);
                        window.refresh();
                    }
                    cx.stop_propagation();
                    return;
                }
                let choose = |index: Option<usize>, window: &mut Window, cx: &mut App| {
                    if let (Some(index), Some(handler)) = (index, key_select.as_ref())
                        && Some(index) != current
                    {
                        handler(index, window, cx);
                    }
                };
                let handled = match ks.key.as_str() {
                    "space" => {
                        keys.update(cx, |p, _| p.open = true);
                        true
                    }
                    "down" if ks.modifiers.alt => {
                        keys.update(cx, |p, _| p.open = true);
                        true
                    }
                    "up" | "down" | "home" | "end" => {
                        let delta: isize = match ks.key.as_str() {
                            "up" => -1,
                            "down" => 1,
                            "home" => -(len as isize),
                            _ => len as isize,
                        };
                        choose(step_index(current, delta, len), window, cx);
                        true
                    }
                    _ => match ks.key_char.as_deref() {
                        Some(ch) if !ch.trim().is_empty() && !ks.modifiers.control => {
                            let found = next_starting_with(&key_items, current, ch);
                            choose(found, window, cx);
                            found.is_some()
                        }
                        _ => false,
                    },
                };
                if handled {
                    cx.stop_propagation();
                    window.refresh();
                }
            });
        }

        let mut root = div().relative().child(face);
        if self.in_own_window {
            let list = ComboList {
                id: ElementId::from((self.id.clone(), "list")),
                items,
                current,
                on_select,
            };
            popup.update(cx, |p, cx| match (open, &p.own_window) {
                (false, Some(_)) => p.close_own_window(cx),
                (true, None) => {
                    if let Some(face) = p.bounds {
                        p.own_window = Some(list.open(face, &popup, window, cx));
                    }
                }
                _ => {}
            });
            return root.when(open, |root| {
                root.on_mouse_down_out(move |_, window, cx| {
                    popup.update(cx, |p, _| p.open = false);
                    window.refresh();
                })
            });
        }
        if open && let Some(anchor) = popup.read(cx).bounds {
            let closer = popup.clone();
            let face_focus = focus.clone();
            let dismiss = move |window: &mut Window, cx: &mut App| {
                closer.update(cx, |p, _| p.open = false);
                if let Some(face_focus) = &face_focus {
                    window.focus(face_focus, cx);
                }
                window.refresh();
            };
            let id = ElementId::from((self.id.clone(), "list"));
            if let Some((details, search)) = self.search {
                root = root.child(ChoiceList {
                    id,
                    anchor,
                    labels: items,
                    details,
                    search,
                    current,
                    on_select: on_select.unwrap_or_else(|| Rc::new(|_, _, _| {})),
                    on_dismiss: Rc::new(dismiss),
                });
            } else {
                let text_width = match self.list_fits_text {
                    true => f32::from(list_width(&items, window, cx)),
                    false => 0.0,
                };
                let mut list = ComboPopupList::new(id, anchor, items, current)
                    .details(self.details)
                    .on_dismiss(dismiss);
                list.presets = self.presets;
                list.min_width = self.list_min_width.max(text_width);
                if let Some(handler) = on_select {
                    list = list.on_select(move |index, window, cx| handler(index, window, cx));
                }
                root = root.child(list);
            }
        }
        root
    }
}

/// The faint line Fusion draws just inside the border of a focused combo.
fn combo_glow(colours: &ControlColours) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(1.7))
        .border_1()
        .border_color(rgba(highlighted_outline(colours.accent).with_alpha(40)))
}

/// qt-final's editable `ComboBox`: a field-coloured [`TextField`]-like box with the same
/// chevron, whose list replaces the text with the picked row. Typing closes the list and completes
/// a known entry, Up and Down step through the entries, and Alt+Down opens the list.
#[derive(IntoElement)]
pub struct EditableComboBox {
    id: ElementId,
    state: Entity<InputState>,
    items: Rc<[SharedString]>,
    values: Option<Rc<[SharedString]>>,
    search: Option<(Rc<[ChoiceDetail]>, ChoiceSearch)>,
    normalize: Option<fn(&str) -> Option<String>>,
    error: bool,
    label: Option<SharedString>,
    description: Option<SharedString>,
    disabled: bool,
    font: Option<(SharedString, f32)>,
    height: Option<f32>,
    on_select: Option<SelectHandler>,
}

struct EditablePopup {
    open_on: Option<SharedString>,
    search_open: bool,
    filter_by_text: bool,
    picked_value: Option<SharedString>,
    highlighted: Option<usize>,
    reveal: bool,
    scroll: ScrollHandle,
    bounds: Option<Bounds<Pixels>>,
    values: Rc<[SharedString]>,
    searchable: bool,
    normalize: Option<fn(&str) -> Option<String>>,
    unselected: usize,
    _typing: Subscription,
}

impl EditablePopup {
    fn new(state: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            open_on: None,
            search_open: false,
            filter_by_text: false,
            picked_value: None,
            highlighted: None,
            reveal: false,
            scroll: ScrollHandle::new(),
            bounds: None,
            values: Rc::default(),
            searchable: false,
            normalize: None,
            unselected: 0,
            _typing: cx.subscribe_in(state, window, Self::on_input_event),
        }
    }

    fn on_input_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                if self.searchable {
                    let typed = state.read(cx).value();
                    if self.picked_value.as_ref() == Some(&typed) {
                        self.picked_value = None;
                        return;
                    }
                    self.picked_value = None;
                    if state.read(cx).focus_handle(cx).is_focused(window) {
                        self.search_open = true;
                        self.filter_by_text = true;
                        self.highlighted = None;
                        self.reveal = true;
                        cx.notify();
                        window.refresh();
                    }
                    return;
                }
                self.complete(state, window, cx);
            }
            InputEvent::Blur => {
                if self.search_open {
                    self.search_open = false;
                    cx.notify();
                    window.refresh();
                }
                if let Some(normalize) = self.normalize {
                    let typed = state.read(cx).value();
                    let trimmed = typed.trim();
                    if let Some(canonical) = normalize(trimmed)
                        && canonical.as_str() != &*typed
                    {
                        self.picked_value = Some(SharedString::from(canonical.clone()));
                        state.update(cx, |input, cx| {
                            input.set_value(canonical, window, cx);
                            cx.emit(InputEvent::Change);
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn complete(
        &mut self,
        state: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = state.read(cx);
        let typed = input.value();
        let end = typed.len();
        if input.is_composing() || input.selected_range() != (end..end) {
            return;
        }
        let grew = end > std::mem::replace(&mut self.unselected, end);
        if !grew {
            return;
        }
        let Some(rest) = completion(&self.values, &typed).map(str::to_owned) else {
            return;
        };
        state.update(cx, |input, cx| {
            let whole = end + rest.len();
            input.insert(rest, window, cx);
            input.set_selected_range_with_direction(end..whole, true, cx);
        });
    }
}

/// What finishes `typed` into the shortest entry that starts with it, as in Qt's editable `ComboBox`.
pub fn completion<'a>(entries: &'a [impl AsRef<str>], typed: &str) -> Option<&'a str> {
    if typed.is_empty() {
        return None;
    }
    entries
        .iter()
        .filter_map(|entry| after_prefix(entry.as_ref(), typed))
        .min_by_key(|rest| rest.len())
        .filter(|rest| !rest.is_empty())
}

fn entry_index(entries: &[SharedString], text: &str) -> Option<usize> {
    entries.iter().position(|entry| entry.trim() == text.trim())
}

fn after_prefix<'a>(entry: &'a str, prefix: &str) -> Option<&'a str> {
    let mut rest = entry.chars();
    prefix
        .chars()
        .all(|wanted| {
            rest.next()
                .is_some_and(|ch| ch.to_lowercase().eq(wanted.to_lowercase()))
        })
        .then_some(rest.as_str())
}

impl EditableComboBox {
    pub fn new(
        id: impl Into<ElementId>,
        state: &Entity<InputState>,
        items: Vec<SharedString>,
    ) -> Self {
        Self::from_shared(id, state, items.into())
    }

    pub fn from_shared(
        id: impl Into<ElementId>,
        state: &Entity<InputState>,
        items: Rc<[SharedString]>,
    ) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            items,
            values: None,
            search: None,
            normalize: None,
            error: false,
            label: None,
            description: None,
            disabled: false,
            font: None,
            height: None,
            on_select: None,
        }
    }

    /// What each row puts in the box, where that isn't the text the list shows.
    pub fn values(mut self, values: Vec<SharedString>) -> Self {
        self.values = Some(values.into());
        self
    }

    pub fn shared_values(mut self, values: Rc<[SharedString]>) -> Self {
        self.values = Some(values);
        self
    }

    /// Filters rows live as the user types without stealing focus from the text input.
    pub fn searchable(mut self, details: Rc<[ChoiceDetail]>, search: ChoiceSearch) -> Self {
        self.search = Some((details, search));
        self
    }

    pub fn error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Normalises the field value when focus leaves if `normalize` returns `Some(canonical)`.
    pub fn normalize(mut self, normalize: fn(&str) -> Option<String>) -> Self {
        self.normalize = Some(normalize);
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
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

    /// Replaces the body font of the text.
    pub fn font(mut self, family: impl Into<SharedString>, size: f32) -> Self {
        self.font = Some((family.into(), size));
        self
    }

    /// Overrides the frame height, for boxes qt-final sizes explicitly.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Called after a picked row has replaced the text.
    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for EditableComboBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let enabled = !self.disabled;
        let popup_id = format!("popup-{}", self.state.entity_id());
        let popup = window.use_keyed_state(
            ElementId::from((self.id.clone(), popup_id)),
            cx,
            |window, cx| EditablePopup::new(&self.state, window, cx),
        );
        let items = self.items;
        let values = self.values.unwrap_or_else(|| Rc::clone(&items));
        let is_searchable = self.search.is_some();
        let text = self.state.read(cx).value();
        let unselected = text.len() - self.state.read(cx).selected_range().len();
        popup.update(cx, |p, _| {
            p.values = Rc::clone(&values);
            p.unselected = unselected;
            p.searchable = is_searchable;
            p.normalize = self.normalize;
        });
        let open = enabled
            && if is_searchable {
                popup.read(cx).search_open
            } else {
                popup.read(cx).open_on.as_ref() == Some(&text)
            };
        let current = entry_index(&values, &text);
        let search_state = if open && let Some((details, _)) = &self.search {
            let query = if popup.read(cx).filter_by_text {
                &*text
            } else {
                ""
            };
            let rows = matching_editable_rows(&items, details, query);
            let chosen = popup.read(cx).highlighted;
            let highlighted = chosen
                .or_else(|| {
                    let canonical = self.normalize.and_then(|normalize| normalize(text.trim()));
                    canonical
                        .and_then(|tag| entry_index(&values, &tag))
                        .or(current)
                })
                .filter(|index| contains_choice(&rows, *index))
                .or_else(|| choice_after(&rows, None, false));
            let reveal = popup.update(cx, |p, _| std::mem::take(&mut p.reveal));
            if reveal
                && let Some(index) = highlighted
                && let Some(at) = row_position(&rows, index)
            {
                popup.read(cx).scroll.scroll_to_item(at);
            }
            Some((rows, highlighted))
        } else {
            None
        };
        let choose: SelectHandler = {
            let state = self.state.clone();
            let popup = popup.clone();
            let on_select = self.on_select;
            let values = Rc::clone(&values);
            Rc::new(move |index, window, cx| {
                if let Some(value) = values.get(index).cloned() {
                    popup.update(cx, |p, _| {
                        p.open_on = None;
                        p.search_open = false;
                        p.picked_value = Some(value.clone());
                        p.unselected = value.len();
                    });
                    state.update(cx, |s, cx| s.set_value(value, window, cx));
                }
                if let Some(handler) = &on_select {
                    handler(index, window, cx);
                }
            })
        };
        let menu = TextMenu::new(&self.state, window, cx);
        let focus = self.state.read(cx).focus_handle(cx);
        let typing = enabled && focus.is_focused(window) && !menu.is_open(cx);
        let look = FieldLook {
            disabled: !enabled,
            editing: open || typing,
            keyboard_focus: typing && tab_focused(&focus, window, cx),
            error: self.error,
            hover_fill: None,
        };
        let mut input = Input::new(&self.state)
            .appearance(false)
            .disabled(!enabled)
            .dims_disabled(false)
            .selection_colors(rgba(c.accent), rgba(c.on_accent))
            .px(px(0.0))
            .py(px(0.0))
            .h_full()
            .line_height(UiFont::label_height(cx))
            .text_size(
                self.font
                    .as_ref()
                    .map_or(body_text(cx), |(_, size)| px(*size)),
            )
            .text_color(rgba(if enabled { c.text } else { c.disabled }));
        if let Some((family, _)) = self.font {
            input = input.font_family(UiFont::resolve_family(family, cx));
        }
        if let Some(label) = self.label.clone() {
            input = input.aria_label(label);
        }
        if let Some(description) = self.description.clone() {
            input = input.aria_description(description);
        }
        let chevron = rgba(if enabled { c.muted } else { c.disabled });
        let recorder = popup.clone();
        let face_bounds = canvas(
            move |bounds, _, cx| {
                recorder.update(cx, |p, _| p.bounds = Some(bounds));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top(px(-1.0))
        .bottom(px(-1.0))
        .left(px(-1.0))
        .right(px(-1.0));
        let dir = program_direction(cx);
        input = input.text_align_by(&shown_text(&self.state, cx));
        let opener = div()
            .id(ElementId::from((self.id.clone(), "opener")))
            .absolute()
            .top_0()
            .bottom_0();
        let mut opener = opener.end_for(dir, px(-1.0)).w(px(27.0)).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    paint_chevron(window, combo_chevron(bounds, 1.0, dir), false, chevron);
                },
            )
            .size_full(),
        );
        if enabled {
            let toggler = popup.clone();
            let opened_on = text.clone();
            let state = self.state.clone();
            opener = opener.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                let should_focus = toggler.update(cx, |p, cx| {
                    if is_searchable {
                        p.search_open = !p.search_open;
                        if p.search_open {
                            p.filter_by_text = false;
                            p.highlighted = current;
                            p.reveal = true;
                        }
                        cx.notify();
                        p.search_open
                    } else {
                        p.open_on = if p.open_on.as_ref() == Some(&opened_on) {
                            None
                        } else {
                            Some(opened_on.clone())
                        };
                        cx.notify();
                        false
                    }
                });
                if should_focus {
                    state.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.stop_propagation();
                window.refresh();
            });
        }
        let mut frame = padded_for(
            field_frame(look, &c),
            dir,
            COMBO_TEXT_LEFT,
            COMBO_TEXT_RIGHT,
        );
        if enabled {
            frame = menu.attach(frame, cx);
        }
        let mut face = frame
            .h(px(self
                .height
                .unwrap_or_else(|| combo_box_height(window, cx))))
            .id(self.id.clone())
            .a11y_combobox(self.label.unwrap_or_default(), text.clone(), open)
            .role(accesskit::Role::EditableComboBox)
            .when_some(self.description, |face, text| face.aria_description(text))
            .child(face_bounds)
            .child(
                div()
                    .absolute()
                    .end_for(dir.flipped(), px(8.0))
                    .end_for(dir, px(27.0))
                    .top_0()
                    .h(px(1.0))
                    .bg(rgba(Colour::from_rgba(0, 0, 0, 18))),
            )
            .when(typing, |face| face.child(combo_glow(&c)))
            .child(
                div()
                    .absolute()
                    .end_for(dir, px(25.0))
                    .top_0()
                    .bottom_0()
                    .w(px(1.0))
                    .bg(rgba(button_outline(&c, typing, enabled))),
            )
            .child(input)
            .child(opener);
        if enabled {
            if let Some((rows, highlighted)) = &search_state {
                let above = choice_after(rows, *highlighted, true);
                let below = choice_after(rows, *highlighted, false);
                let picked = *highlighted;
                let move_to = |target: Option<usize>| {
                    let popup = popup.clone();
                    move |window: &mut Window, cx: &mut App| {
                        popup.update(cx, |p, cx| {
                            p.highlighted = target;
                            p.reveal = true;
                            cx.notify();
                        });
                        cx.stop_propagation();
                        window.refresh();
                    }
                };
                let (up, down) = (move_to(above), move_to(below));
                let accept = Rc::clone(&choose);
                let esc_popup = popup.clone();
                face = face
                    .capture_action(move |_: &MoveUp, window, cx| up(window, cx))
                    .capture_action(move |_: &MoveDown, window, cx| down(window, cx))
                    .capture_action(move |_: &Enter, window, cx| {
                        if let Some(index) = picked {
                            accept(index, window, cx);
                            window.refresh();
                        }
                        cx.stop_propagation();
                    })
                    .capture_action(move |_: &Escape, window, cx| {
                        esc_popup.update(cx, |p, cx| {
                            p.search_open = false;
                            cx.notify();
                        });
                        cx.stop_propagation();
                        window.refresh();
                    });
            } else {
                let step = |delta: isize| {
                    let choose = Rc::clone(&choose);
                    let values = Rc::clone(&values);
                    let state = self.state.clone();
                    move |window: &mut Window, cx: &mut App| {
                        let current = entry_index(&values, &state.read(cx).value());
                        let next = step_index(current, delta, values.len());
                        if let Some(index) = next.filter(|_| next != current) {
                            choose(index, window, cx);
                            window.refresh();
                        }
                        cx.stop_propagation();
                    }
                };
                let (up, down) = (step(-1), step(1));
                let opener = popup.clone();
                let open_on = text.clone();
                face = face
                    .capture_action(move |_: &MoveUp, window, cx| up(window, cx))
                    .capture_action(move |_: &MoveDown, window, cx| down(window, cx))
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let keys = &event.keystroke;
                        if keys.key == "down" && keys.modifiers.alt {
                            opener.update(cx, |p, _| {
                                if is_searchable {
                                    p.search_open = true;
                                    p.filter_by_text = false;
                                    p.highlighted = current;
                                    p.reveal = true;
                                } else {
                                    p.open_on = Some(open_on.clone());
                                }
                            });
                            cx.stop_propagation();
                            window.refresh();
                        }
                    });
            }
            let opened = popup.clone();
            let field_focus = focus.clone();
            face = popup_actions(face, open, move |open, window, cx| {
                opened.update(cx, |p, _| {
                    if is_searchable {
                        p.search_open = open;
                        if open {
                            p.filter_by_text = false;
                            p.highlighted = current;
                            p.reveal = true;
                        }
                    } else {
                        p.open_on = open.then(|| text.clone());
                    }
                });
                if !open {
                    window.focus(&field_focus, cx);
                }
            });
        }

        let mut root = div().relative().child(face);
        if open && let Some(anchor) = popup.read(cx).bounds {
            if let (Some((details, search)), Some((rows, highlighted))) =
                (self.search, search_state)
            {
                let closer = popup.clone();
                let hoverer = popup.clone();
                let scroll = popup.read(cx).scroll.clone();
                let list = FilteredChoiceList {
                    id: ElementId::from((self.id.clone(), "list")),
                    anchor,
                    labels: items,
                    details,
                    rows,
                    no_matches: search.no_matches,
                    current,
                    highlighted,
                    scroll,
                    on_hover: Rc::new(move |index, cx| {
                        hoverer.update(cx, |p, cx| {
                            if p.highlighted != Some(index) {
                                p.highlighted = Some(index);
                                cx.notify();
                            }
                        });
                    }),
                    on_select: Rc::new(move |index, window, cx| {
                        choose(index, window, cx);
                        window.refresh();
                    }),
                    on_dismiss: Rc::new(move |window, cx| {
                        closer.update(cx, |p, cx| {
                            p.search_open = false;
                            cx.notify();
                        });
                        window.refresh();
                    }),
                };
                root = root.child(list);
            } else {
                let closer = popup.clone();
                let field_focus = focus.clone();
                let list = ComboPopupList::new(
                    ElementId::from((self.id.clone(), "list")),
                    anchor,
                    items,
                    current,
                )
                .on_dismiss(move |window, cx| {
                    closer.update(cx, |p, _| p.open_on = None);
                    window.focus(&field_focus, cx);
                    window.refresh();
                })
                .on_select(move |index, window, cx| choose(index, window, cx));
                root = root.child(list);
            }
        }
        root
    }
}

pub type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

const LIST_FRAME: f32 = 4.0;
const LIST_ROW_PADDING: f32 = 6.0;

struct PopupListState {
    focus: FocusHandle,
    highlighted: Option<usize>,
    scroll: ScrollHandle,
    focused: bool,
}

/// The list of qt-final's non-editable `ComboBox` (Fusion): drawn in the window over the
/// combo at its width, panel colour with a line border and radius 6, 24 px rows with the
/// current item semibold and the highlighted one on the selection colour. It takes focus
/// while open: Up/Down/Home/End/Page keys move, Enter/Space pick, Esc or a click outside
/// dismiss, and typing jumps to the next item starting with that letter.
#[derive(IntoElement)]
pub struct ComboPopupList {
    id: ElementId,
    anchor: Bounds<Pixels>,
    items: Rc<[SharedString]>,
    details: Rc<[SharedString]>,
    current: Option<usize>,
    presets: Option<ComboPresets>,
    min_width: f32,
    fills_window: bool,
    on_select: Option<SelectHandler>,
    on_dismiss: Option<DismissHandler>,
}

impl ComboPopupList {
    /// `anchor` is the combo's bounds in window coordinates.
    pub fn new(
        id: impl Into<ElementId>,
        anchor: Bounds<Pixels>,
        items: impl Into<Rc<[SharedString]>>,
        current: Option<usize>,
    ) -> Self {
        Self {
            id: id.into(),
            anchor,
            items: items.into(),
            details: Rc::default(),
            current,
            presets: None,
            min_width: 0.0,
            fills_window: false,
            on_select: None,
            on_dismiss: None,
        }
    }

    /// Muted text at the right end of each row.
    pub fn details(mut self, details: Rc<[SharedString]>) -> Self {
        self.details = details;
        self
    }

    /// Called with the picked row; the list then also dismisses.
    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ComboPopupList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let current = self.current;
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| PopupListState {
            focus: cx.focus_handle(),
            highlighted: current,
            scroll: ScrollHandle::new(),
            focused: false,
        });
        let (focus, highlighted, scroll, focused) = {
            let s = state.read(cx);
            (s.focus.clone(), s.highlighted, s.scroll.clone(), s.focused)
        };
        if !focused {
            let first_focus = focus.clone();
            window.defer(cx, move |window, cx| window.focus(&first_focus, cx));
            if let Some(index) = highlighted {
                scroll.scroll_to_item(index);
            }
            state.update(cx, |s, _| s.focused = true);
        }
        let margins = if self.fills_window { 0.0 } else { 12.0 };
        let room = f32::from(window.viewport_size().height) - margins;
        let rows_height: f32 = match &self.presets {
            Some(presets) => (0..self.items.len()).map(|i| presets.row_height(i)).sum(),
            None => self.items.len() as f32 * ComboBox::ROW_HEIGHT,
        };
        let height = (rows_height + LIST_FRAME).min(room.max(0.0));
        let items = Rc::clone(&self.items);
        let len = items.len();
        let pick: SelectHandler = {
            let on_select = self.on_select.clone();
            let on_dismiss = self.on_dismiss.clone();
            Rc::new(move |index, window, cx| {
                if let Some(dismiss) = &on_dismiss {
                    dismiss(window, cx);
                }
                if let Some(select) = &on_select
                    && Some(index) != current
                {
                    select(index, window, cx);
                }
            })
        };
        let dismiss: DismissHandler = {
            let on_dismiss = self.on_dismiss.clone();
            Rc::new(move |window, cx| {
                if let Some(dismiss) = &on_dismiss {
                    dismiss(window, cx);
                }
            })
        };

        let key_state = state.clone();
        let key_pick = Rc::clone(&pick);
        let key_dismiss = Rc::clone(&dismiss);
        let key_items = Rc::clone(&items);
        let page = ((height / ComboBox::ROW_HEIGHT).floor() as isize).max(1);
        let accent = self.presets.as_ref().is_some_and(|presets| presets.accent);
        let mut list = div()
            .id(self.id.clone())
            .track_focus(&focus)
            .track_scroll(&scroll)
            .role(accesskit::Role::ListBox)
            .occlude()
            .w(self.anchor.size.width.max(px(self.min_width)))
            .h(px(height))
            .overflow_y_scroll()
            .p(px(1.0))
            .bg(rgba(if accent { c.field } else { c.panel }))
            .border_1()
            .border_color(rgba(c.line))
            .rounded(px(POPUP_RADIUS))
            .shadow(offset_shadow(c.shadow(), 0.2))
            .text_color(rgba(c.text))
            .flex()
            .flex_col()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                let now = key_state.read(cx).highlighted;
                let moved = match ks.key.as_str() {
                    "escape" => {
                        key_dismiss(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "enter" | "space" => {
                        if let Some(index) = now {
                            key_pick(index, window, cx);
                        } else {
                            key_dismiss(window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    "up" => step_index(now, -1, len),
                    "down" => step_index(now, 1, len),
                    "pageup" => step_index(now, -page, len),
                    "pagedown" => step_index(now, page, len),
                    "home" => step_index(None, 1, len),
                    "end" => step_index(None, -1, len),
                    _ => match ks.key_char.as_deref() {
                        Some(ch) if !ch.trim().is_empty() && !ks.modifiers.control => {
                            next_starting_with(&key_items, now, ch)
                        }
                        _ => return,
                    },
                };
                if let Some(index) = moved {
                    key_state.update(cx, |s, _| {
                        s.highlighted = Some(index);
                        s.scroll.scroll_to_item(index);
                    });
                }
                cx.stop_propagation();
                window.refresh();
            });
        let outside = Rc::clone(&dismiss);
        list = list.on_mouse_down_out(move |_, window, cx| outside(window, cx));
        let dir = program_direction(cx);
        for (index, text) in items.iter().enumerate() {
            let hover_state = state.clone();
            let mut row = div()
                .id(ElementId::from((self.id.clone(), format!("row-{index}"))))
                .role(accesskit::Role::ListBoxOption)
                .aria_label(text.clone())
                .aria_selected(Some(index) == current)
                .flex_shrink_0()
                .h(px(ComboBox::ROW_HEIGHT))
                .px(px(LIST_ROW_PADDING))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .whitespace_nowrap()
                .on_hover(move |hovered: &bool, window, cx| {
                    if *hovered {
                        hover_state.update(cx, |s, _| s.highlighted = Some(index));
                        window.refresh();
                    }
                });
            row = match &self.presets {
                Some(presets) => {
                    let on_accent = accent && Some(index) == highlighted;
                    presets.row(row, &self.id, index, text, on_accent, cx)
                }
                None => row.child(plain_row_label(text)),
            };
            if Some(index) == current && self.presets.is_none() {
                row = row.font_weight(FontWeight::SEMIBOLD);
            }
            if let Some(detail) = self.details.get(index) {
                row = row.justify_between().gap(px(12.0)).child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgba(c.muted))
                        .child(detail.clone()),
                );
            }
            if Some(index) == highlighted {
                let fill = if accent { c.accent } else { c.select };
                let pressed = over(c.pressed, Some(fill));
                row = row
                    .aria_active_descendant()
                    .bg(rgba(fill))
                    .active(move |s| s.bg(rgba(pressed)));
            }
            let row_pick = Rc::clone(&pick);
            row = row.on_click(move |_, window, cx| row_pick(index, window, cx));
            list = list.child(row);
        }
        if self.fills_window {
            return list.size_full().rounded_none().into_any_element();
        }
        deferred(
            anchored()
                .attach(self.anchor, Anchor::TopLeft)
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(px(6.0))
                .child(div().child(list).child(crate::covers_web_views())),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpinBoxEvent {
    Changed(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpinArrow {
    Up,
    Down,
}

type SpinFormat = Box<dyn Fn(&str) -> String>;

const NUMBER_PLACE: &str = "\u{1}";

/// A [`SpinBox::set_format`] text from a message whose `$arg1` is the number, such as "10 ms".
/// Set it again when the language changes.
pub fn number_format(i18n: &I18n, message: &str) -> impl Fn(&str) -> String + 'static {
    let mut args = FluentArgs::new();
    args.set("arg1", NUMBER_PLACE);
    let text = i18n.format(message, &args);
    move |number| text.replace(NUMBER_PLACE, number)
}

impl SpinArrow {
    const fn steps(self) -> i64 {
        match self {
            Self::Up => 1,
            Self::Down => -1,
        }
    }
}

struct HeldArrow {
    repeated: bool,
    _repeat: Task<()>,
}

/// qt-final's `SpinBox`: centred digits between an 8 px start inset and two 12 × 10 step
/// arrows 4 px from the other edge; Up/Down step it, typing commits on Enter
/// or when focus leaves.
pub struct SpinBox {
    input: Entity<InputState>,
    value: i64,
    min: i64,
    max: i64,
    step: i64,
    decimals: u32,
    disabled: bool,
    aria_label: Option<SharedString>,
    hovered: Option<SpinArrow>,
    format: Option<SpinFormat>,
    held: Option<HeldArrow>,
    _input_sub: Subscription,
}

impl EventEmitter<SpinBoxEvent> for SpinBox {}

impl Focusable for SpinBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl SpinBox {
    pub fn new(
        value: i64,
        min: i64,
        max: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = value.clamp(min, max);
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).context_menu(false);
            input.set_value(value_text(value, 0), window, cx);
            input
        });
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_text(window, cx);
            }
        });
        Self {
            input,
            value,
            min,
            max,
            step: 1,
            decimals: 0,
            disabled: false,
            aria_label: None,
            hovered: None,
            format: None,
            held: None,
            _input_sub: sub,
        }
    }

    pub fn value(&self) -> i64 {
        self.value
    }

    pub fn typed_value(&self, cx: &App) -> Option<i64> {
        self.parse_text(cx).map(|v| v.clamp(self.min, self.max))
    }

    pub fn set_step(&mut self, step: i64) {
        self.step = step.max(1);
    }

    /// Shows `value / 10^decimals` with that many decimals, as qt-final's `textFromValue` does
    /// for the lyrics import's centisecond spin boxes; the value stays an integer.
    pub fn set_decimals(&mut self, decimals: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.decimals = decimals;
        let text = self.format_value(self.value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        cx.notify();
    }

    pub fn set_aria_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.aria_label = Some(label.into());
        cx.notify();
    }

    /// Puts text around the shown number, such as a unit; typing takes the number out of it again,
    /// and text without one is 0.
    pub fn set_format(
        &mut self,
        format: impl Fn(&str) -> String + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.format = Some(Box::new(format));
        let text = self.format_value(self.value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }

    pub fn set_value_quiet(&mut self, value: i64, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.clamp(self.min, self.max);
        self.value = value;
        let text = self.format_value(value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        cx.notify();
    }

    pub fn set_value(&mut self, value: i64, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.clamp(self.min, self.max);
        let changed = value != self.value;
        self.value = value;
        let text = self.format_value(value);
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        if changed {
            cx.emit(SpinBoxEvent::Changed(value));
        }
        cx.notify();
    }

    pub fn step_by(&mut self, steps: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.disabled {
            self.set_value(self.value.saturating_add(steps * self.step), window, cx);
        }
    }

    fn step_typed(&mut self, steps: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(window, cx);
        self.step_by(steps, window, cx);
    }

    /// Takes the typed text as the value, as QtQuick's `SpinBox` does when its dialog accepts.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_text(window, cx);
    }

    fn format_value(&self, value: i64) -> String {
        let number = value_text(value, self.decimals);
        match &self.format {
            Some(format) => format(&number),
            None => number,
        }
    }

    fn parse_text(&self, cx: &App) -> Option<i64> {
        parse_value(&self.input.read(cx).value(), self.decimals)
    }

    /// Presses a step arrow: takes the focus, so typing goes to this box, and starts QtQuick's
    /// auto-repeat, 300 ms before the first repeat and 100 ms between them.
    fn hold(&mut self, arrow: SpinArrow, window: &mut Window, cx: &mut Context<Self>) {
        if self.disabled {
            return;
        }
        self.commit_text(window, cx);
        let focus = self.input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        let repeat = cx.spawn_in(window, async move |this, cx| {
            let mut wait = Duration::from_millis(300);
            loop {
                cx.background_executor().timer(wait).await;
                wait = Duration::from_millis(100);
                let stepped = this.update_in(cx, |this, window, cx| {
                    if let Some(held) = &mut this.held {
                        held.repeated = true;
                    }
                    this.step_by(arrow.steps(), window, cx);
                });
                if stepped.is_err() {
                    return;
                }
            }
        });
        self.held = Some(HeldArrow {
            repeated: false,
            _repeat: repeat,
        });
    }

    fn release(&mut self, arrow: SpinArrow, window: &mut Window, cx: &mut Context<Self>) {
        if self.held.take().is_none_or(|held| !held.repeated) {
            self.step_by(arrow.steps(), window, cx);
        }
    }

    /// Takes the typed text as the value, as Qt does when editing finishes.
    pub fn commit_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unread = if self.format.is_some() { 0 } else { self.value };
        let value = self.parse_text(cx).unwrap_or(unread);
        self.set_value(value, window, cx);
    }

    fn arrow(
        &self,
        which: SpinArrow,
        height: f32,
        c: &ControlColours,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hovered = self.hovered == Some(which);
        let ink = rgba(if hovered { c.text } else { c.muted });
        let up = which == SpinArrow::Up;
        let hover = c.hover;
        let pressed = c.pressed;
        let arrow = div()
            .id(if up { "spin-up" } else { "spin-down" })
            .absolute();
        let arrow = if program_direction(cx).is_rtl() {
            arrow.left(px(3.0))
        } else {
            arrow.right(px(3.0))
        };
        arrow
            .top(px(if up {
                height / 2.0 - 11.0
            } else {
                height / 2.0 - 1.0
            }))
            .w(px(12.0))
            .h(px(10.0))
            .rounded(px(2.0))
            .hover(move |s| s.bg(rgba(hover)))
            .active(move |s| s.bg(rgba(pressed)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                this.hovered = hovered.then_some(which);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.hold(which, window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.held = None),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.release(which, window, cx)))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let at = Bounds::new(
                            point(bounds.origin.x + px(2.0), bounds.origin.y + px(3.0)),
                            gpui::size(px(8.0), px(4.0)),
                        );
                        paint_chevron(window, at, up, ink);
                    },
                )
                .size_full(),
            )
    }
}

impl Render for SpinBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let height = spin_box_height(window, cx);
        let focus = self.input.read(cx).focus_handle(cx);
        let editing = !self.disabled && focus.is_focused(window);
        let look = FieldLook {
            disabled: self.disabled,
            editing,
            keyboard_focus: editing && tab_key_focused(&focus, window, cx),
            error: false,
            hover_fill: None,
        };
        let mut input = Input::new(&self.input)
            .appearance(false)
            .disabled(self.disabled)
            .dims_disabled(false)
            .selection_colors(rgba(c.accent), rgba(c.on_accent))
            .px(px(0.0))
            .py(px(0.0))
            .h_full()
            .line_height(UiFont::label_height(cx))
            .text_size(body_text(cx))
            .text_center()
            .text_color(rgba(if self.disabled { c.disabled } else { c.text }));
        if let Some(label) = self.aria_label.clone() {
            input = input.aria_label(label);
        }
        let shown = |value| shown_number(value, self.decimals);
        let mut frame = padded_for(field_frame(look, &c), program_direction(cx), 8.0, 20.0)
            .id("hikari-spin-box")
            .role(accesskit::Role::SpinButton)
            .aria_numeric_value(shown(self.value))
            .aria_min_numeric_value(shown(self.min))
            .aria_max_numeric_value(shown(self.max))
            .aria_numeric_value_step(shown(self.step))
            .h(px(height))
            .min_w(px(60.0))
            .child(input);
        if let Some(label) = self.aria_label.clone() {
            frame = frame.aria_label(label);
        }
        frame = frame.capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            let steps = match event.keystroke.key.as_str() {
                "up" => 1,
                "down" => -1,
                "pageup" => 10,
                "pagedown" => -10,
                _ => return,
            };
            this.step_typed(steps, window, cx);
            cx.stop_propagation();
        }));
        if !self.disabled {
            for (action, steps) in [
                (accesskit::Action::Increment, 1),
                (accesskit::Action::Decrement, -1),
            ] {
                let spin = cx.entity().downgrade();
                frame = frame.on_a11y_action(action, move |_, window, cx| {
                    let _ = spin.update(cx, |this, cx| this.step_typed(steps, window, cx));
                });
            }
            let spin = cx.entity().downgrade();
            frame = frame.on_a11y_action(accesskit::Action::SetValue, move |data, window, cx| {
                if let Some(number) = requested_number(data) {
                    let _ = spin.update(cx, |this, cx| {
                        this.set_value(stored_number(number, this.decimals), window, cx);
                    });
                }
            });
            frame = frame
                .child(self.arrow(SpinArrow::Up, height, &c, cx))
                .child(self.arrow(SpinArrow::Down, height, &c, cx));
        }
        frame
    }
}

/// qt-final `ComboBox`: only the text line itself grows the 24 px box.
fn combo_box_height(window: &Window, cx: &App) -> f32 {
    CONTROL_HEIGHT.max(label_height(window, cx))
}

/// qt-final's `SpinBox` is Fusion's, which keeps its 4 px top and bottom padding around the
/// text, so it stands taller than the 24 px `FieldBackground` it draws.
pub fn spin_box_height(window: &Window, cx: &App) -> f32 {
    CONTROL_HEIGHT.max(label_height(window, cx) + 8.0)
}

fn shown_number(value: i64, decimals: u32) -> f64 {
    value as f64 / 10f64.powi(decimals as i32)
}

fn stored_number(shown: f64, decimals: u32) -> i64 {
    (shown * 10f64.powi(decimals as i32)).round() as i64
}

fn value_text(value: i64, decimals: u32) -> String {
    if decimals == 0 {
        return value.to_string();
    }
    format!("{:.*}", decimals as usize, shown_number(value, decimals))
}

fn parse_value(text: &str, decimals: u32) -> Option<i64> {
    let kept: String = text
        .chars()
        .filter_map(|c| match c {
            '0'..='9' | '-' => Some(c),
            '.' | ',' if decimals > 0 => Some('.'),
            _ => None,
        })
        .collect();
    if decimals == 0 {
        return kept.parse().ok();
    }
    let number: f64 = kept.parse().ok()?;
    Some(stored_number(number, decimals))
}

#[cfg(test)]
mod tests {
    use super::{
        ChoiceDetail, ChoiceSearch, EditableComboBox, FieldInput, TextArea, int_input, parse_value,
        shown_number, stored_number, value_text,
    };
    use gpui::{
        Context, Entity, IntoElement, Modifiers, MouseButton, Render, TestAppContext, Window, div,
        point, prelude::*, px, size,
    };
    use gpui_component::input::{InputState, TextareaState};

    struct ShortText(Entity<TextareaState>);

    impl Render for ShortText {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(TextArea::new("text", &self.0).least_height(80.0))
        }
    }

    #[gpui::test]
    fn a_press_below_a_short_text_edits_its_last_line(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let (view, cx) = cx.add_window_view(|window, cx| {
            ShortText(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 9)
                    .default_value("ab\ncd")
            }))
        });
        cx.simulate_resize(size(px(300.0), px(200.0)));
        cx.run_until_parked();

        let below = point(px(200.0), px(74.0));
        cx.simulate_mouse_down(below, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::default());
        cx.simulate_input("e");

        let text = view.read_with(cx, |view, cx| view.0.read(cx).value());
        assert_eq!(text, "ab\ncde");
    }

    struct Names(Entity<InputState>);

    impl Render for Names {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let names = ["Narrator", "Nanami", "Zoe"].map(Into::into).to_vec();
            div()
                .size_full()
                .child(EditableComboBox::new("names", &self.0, names))
        }
    }

    #[gpui::test]
    fn an_editable_combo_box_steps_completes_and_opens_from_the_keyboard(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let (view, cx) =
            cx.add_window_view(|window, cx| Names(cx.new(|cx| InputState::new(window, cx))));
        let input = view.read_with(cx, |view, _| view.0.clone());
        input.update_in(cx, |input, window, cx| input.focus(window, cx));
        cx.run_until_parked();
        let mut after = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            input.read_with(cx, |input, _| {
                (input.value().to_string(), input.selected_range())
            })
        };

        assert_eq!(after("down down").0, "Nanami");
        assert_eq!(after("up up").0, "Narrator");
        assert_eq!(after("ctrl-a n"), ("nanami".to_owned(), 1..6));
        assert_eq!(after("a r"), ("narrator".to_owned(), 3..8));
        assert_eq!(after("end"), ("narrator".to_owned(), 8..8));
        assert_eq!(after("backspace"), ("narrato".to_owned(), 7..7));
        assert_eq!(after("alt-down down down enter").0, "Nanami");
    }

    struct Languages(Entity<InputState>);

    impl Render for Languages {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let labels = ["it \u{b7} Italian", "ta \u{b7} Tamil"]
                .map(Into::into)
                .to_vec();
            let details = ["it", "ta"].map(|id| ChoiceDetail {
                id: id.into(),
                group: None,
            });
            let search = ChoiceSearch {
                placeholder: "Search".into(),
                no_matches: "None".into(),
            };
            div().size_full().child(
                EditableComboBox::new("languages", &self.0, labels)
                    .values(["it", "ta"].map(Into::into).to_vec())
                    .searchable(details.into(), search)
                    .normalize(|text| Some(text.to_lowercase())),
            )
        }
    }

    #[gpui::test]
    fn enter_keeps_an_exactly_typed_value_over_an_earlier_partial_match(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let (view, cx) =
            cx.add_window_view(|window, cx| Languages(cx.new(|cx| InputState::new(window, cx))));
        let input = view.read_with(cx, |view, _| view.0.clone());
        input.update_in(cx, |input, window, cx| input.focus(window, cx));
        cx.run_until_parked();
        for (typed, picked) in [("ta", "ta"), ("TA", "ta"), ("tal", "it")] {
            cx.simulate_keystrokes("ctrl-a");
            cx.simulate_input(typed);
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
            let value = input.read_with(cx, |input, _| input.value());
            assert_eq!(value, picked, "{typed}");
        }
    }

    #[test]
    fn int_input_keeps_partial_values_like_qt_int_validator() {
        use FieldInput::{Acceptable, Intermediate, Invalid};
        let alpha = |text| int_input(text, 0, 255);
        assert_eq!(alpha(""), Intermediate);
        assert_eq!(alpha("0"), Acceptable);
        assert_eq!(alpha("255"), Acceptable);
        assert_eq!(alpha("256"), Invalid);
        assert_eq!(alpha("-"), Invalid);
        assert_eq!(alpha("-1"), Invalid);
        assert_eq!(alpha("1a"), Invalid);
        let signed = |text| int_input(text, -10_000, 10_000);
        assert_eq!(signed("-"), Intermediate);
        assert_eq!(signed("-10000"), Acceptable);
        assert_eq!(signed("-10001"), Invalid);
        let from_hundred = |text| int_input(text, 100, 13_000);
        assert_eq!(from_hundred("1"), Intermediate);
        assert_eq!(from_hundred("13001"), Invalid);
    }

    #[test]
    fn spin_box_text_keeps_the_integer_value() {
        assert_eq!(value_text(250, 2), "2.50");
        assert_eq!(value_text(-5, 2), "-0.05");
        assert_eq!(value_text(42, 0), "42");
        assert_eq!(shown_number(250, 2), 2.5);
        for value in [0, 7, 250, 5000, 3_600_000] {
            assert_eq!(stored_number(shown_number(value, 2), 2), value);
            assert_eq!(parse_value(&value_text(value, 2), 2), Some(value));
        }
        assert_eq!(parse_value("1,25", 2), Some(125));
        assert_eq!(parse_value("12 frames", 0), Some(12));
        assert_eq!(parse_value("25 ms", 0), Some(25));
        assert_eq!(parse_value("-40 ms", 0), Some(-40));
        assert_eq!(parse_value("2.50 s", 2), Some(250));
        assert_eq!(parse_value("1.5", 0), Some(15));
        assert_eq!(parse_value("", 2), None);
    }
}
