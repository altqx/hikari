use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, KeyboardButton, KeyboardClickEvent, MouseButton, Pixels, RenderOnce,
    SharedString, Stateful, Window, canvas, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_theme::{Colour, IconBridge, IconColours};

use super::focus::{
    control_focus, is_space_click, note_push_button, space_activates, space_held, tab_focused,
};
use super::style::{
    BUTTON_RADIUS, CONTROL_HEIGHT, ControlColours, ICON, LABEL_SPACING, button_height, darker,
    focus_outline, over, rgba, transparent, with_opacity,
};
use super::tooltip::with_tooltip;
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _, program_direction};

type MenuOpener = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Which of qt-final's push buttons to draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// `style/Button.qml`.
    #[default]
    Normal,
    /// `style/Button.qml` with `highlighted`.
    Highlighted,
    /// `style/Button.qml` with `flat`.
    Flat,
    /// `PrimaryButton.qml`.
    Primary,
    /// `PrimaryButton.qml` with `quiet`.
    QuietPrimary,
    /// `DangerButton.qml`.
    Danger,
}

/// Which side of a [`ButtonKind::Primary`] button is joined to a neighbour (a split button).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JoinedEdges {
    pub left: bool,
    pub right: bool,
}

const LIST_CHEVRON: f32 = 12.0;

/// A push button drawn as qt-final drew it: 24 px tall, 80 px wide at least, 12 × 3 px padding.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    content: Option<AnyElement>,
    icon: Option<SharedString>,
    icon_colours: Option<(Colour, Colour)>,
    kind: ButtonKind,
    disabled: bool,
    checked: bool,
    joined: JoinedEdges,
    height: Option<f32>,
    min_width: f32,
    side_padding: f32,
    elide: bool,
    struck: bool,
    tooltip: Option<SharedString>,
    aria_label: Option<SharedString>,
    aria_description: Option<SharedString>,
    focus: Option<FocusHandle>,
    tab_index: Option<isize>,
    focusable: bool,
    on_click: Option<ClickHandler>,
    menu: Option<(SharedString, MenuOpener)>,
    opens_list: bool,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            content: None,
            icon: None,
            icon_colours: None,
            kind: ButtonKind::Normal,
            disabled: false,
            checked: false,
            joined: JoinedEdges::default(),
            height: None,
            min_width: 80.0,
            side_padding: 12.0,
            elide: false,
            struck: false,
            tooltip: None,
            aria_label: None,
            aria_description: None,
            focus: None,
            tab_index: None,
            focusable: true,
            menu: None,
            opens_list: false,
            on_click: None,
        }
    }

    /// A chevron at the button's end, 20 px wide, that opens a menu under the whole button; Alt+Down
    /// opens it too. `open` gets the button's bounds in the window.
    pub fn menu(
        mut self,
        name: impl Into<SharedString>,
        open: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu = Some((name.into(), Rc::new(open)));
        self
    }

    /// Fills its row with the label at the start and a chevron at the end, and is announced as a
    /// combo box whose value is the label, as qt-final's model buttons are.
    pub fn opens_list(mut self) -> Self {
        self.opens_list = true;
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn primary(self) -> Self {
        self.kind(ButtonKind::Primary)
    }

    pub fn danger(self) -> Self {
        self.kind(ButtonKind::Danger)
    }

    pub fn flat(self) -> Self {
        self.kind(ButtonKind::Flat)
    }

    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        self.icon = Some(role.into());
        self
    }

    /// Qt's `contentItem`: drawn in place of the label, which stays the button's name.
    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    /// Draws the icon in `ink` and `accent` instead of the theme's icon colours.
    pub fn icon_colours(mut self, ink: Colour, accent: Colour) -> Self {
        self.icon_colours = Some((ink, accent));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn joined(mut self, joined: JoinedEdges) -> Self {
        self.joined = joined;
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Overrides the height, for buttons qt-final sizes explicitly.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Strikes the label through.
    pub fn struck(mut self, struck: bool) -> Self {
        self.struck = struck;
        self
    }

    pub fn side_padding(mut self, padding: f32) -> Self {
        self.side_padding = padding;
        self
    }

    /// Lets a row narrower than the button shrink it, eliding the label at the end, as qt-final's
    /// IconLabel does when its layout gives the button less than its implicit width.
    pub fn elide(mut self) -> Self {
        self.elide = true;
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

    /// The accessible name, where it says more than the visible label.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn aria_description(mut self, description: impl Into<SharedString>) -> Self {
        self.aria_description = Some(description.into());
        self
    }

    pub fn tab_index(mut self, index: isize) -> Self {
        self.tab_index = Some(index);
        self
    }

    /// Qt's `focusPolicy: Qt.NoFocus`: clickable, never focused.
    pub fn no_focus(mut self) -> Self {
        self.focusable = false;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

struct ButtonLook {
    base: Option<Colour>,
    hover: Option<Colour>,
    down: Option<Colour>,
    border: Option<Colour>,
    hover_border: Option<Colour>,
    ink: Colour,
    bold: bool,
}

fn look(kind: ButtonKind, checked: bool, disabled: bool, c: &ControlColours) -> ButtonLook {
    let darker_by = |light: f32, dark: f32| darker(c.accent, if c.dark { dark } else { light });
    match kind {
        ButtonKind::Normal => {
            let base = (!disabled).then_some(c.raised);
            let resting = if checked && !disabled {
                Some(over(c.pressed, base))
            } else {
                base
            };
            let border = if disabled {
                Some(c.field_border_disabled())
            } else if checked && c.high_contrast {
                Some(c.accent)
            } else {
                Some(c.button_border())
            };
            ButtonLook {
                base: resting,
                hover: (!disabled).then(|| over(if checked { c.pressed } else { c.hover }, base)),
                down: (!disabled).then(|| over(c.pressed, base)),
                border,
                hover_border: (!disabled).then(|| c.button_border_hover()),
                ink: if disabled { c.disabled } else { c.text },
                bold: false,
            }
        }
        ButtonKind::Flat => {
            let resting = if checked && !disabled {
                Some(if c.high_contrast {
                    c.select
                } else {
                    over(c.pressed, None)
                })
            } else {
                None
            };
            let border = (checked && !disabled && c.high_contrast).then_some(c.accent);
            let hover_border = (!disabled && !checked && c.high_contrast).then_some(c.line);
            ButtonLook {
                base: resting,
                hover: (!disabled).then_some(if checked { c.pressed } else { c.hover }),
                down: (!disabled).then_some(c.pressed),
                border,
                hover_border,
                ink: if disabled { c.disabled } else { c.text },
                bold: false,
            }
        }
        ButtonKind::Highlighted if !disabled => {
            let hover = darker_by(1.12, 1.08);
            let down = darker_by(1.28, 1.2);
            ButtonLook {
                base: Some(if checked { down } else { c.accent }),
                hover: Some(if checked { down } else { hover }),
                down: Some(down),
                border: Some(c.accent),
                hover_border: Some(hover),
                ink: c.on_accent,
                bold: true,
            }
        }
        ButtonKind::Primary if !disabled => {
            let hover = darker_by(1.14, 1.09);
            let down = darker_by(1.30, 1.22);
            ButtonLook {
                base: Some(c.accent),
                hover: Some(hover),
                down: Some(down),
                border: c.high_contrast.then_some(c.accent),
                hover_border: c.high_contrast.then_some(c.text),
                ink: c.on_accent,
                bold: true,
            }
        }
        ButtonKind::Primary | ButtonKind::Highlighted | ButtonKind::QuietPrimary => ButtonLook {
            base: None,
            hover: (!disabled).then_some(c.hover),
            down: (!disabled).then_some(c.pressed),
            border: Some(if disabled {
                c.field_border_disabled()
            } else {
                c.button_border()
            }),
            hover_border: (!disabled).then(|| c.button_border_hover()),
            ink: if disabled { c.disabled } else { c.text },
            bold: true,
        },
        ButtonKind::Danger => {
            let base = (!disabled).then(|| {
                if c.high_contrast {
                    c.raised
                } else {
                    over(with_opacity(c.danger, 0.08), Some(c.raised))
                }
            });
            let border = Some(if disabled {
                c.field_border_disabled()
            } else if c.high_contrast {
                c.danger
            } else {
                with_opacity(c.danger, 0.55)
            });
            ButtonLook {
                base,
                hover: (!disabled).then(|| over(with_opacity(c.danger, 0.14), Some(c.raised))),
                down: (!disabled).then(|| over(with_opacity(c.danger, 0.24), Some(c.raised))),
                border,
                hover_border: (!disabled).then_some(c.danger),
                ink: if disabled { c.disabled } else { c.danger },
                bold: false,
            }
        }
    }
}

fn button_icon_colours(
    kind: ButtonKind,
    disabled: bool,
    ink: Colour,
    colours: &ControlColours,
    explicit: Option<(Colour, Colour)>,
) -> (Colour, Colour) {
    if disabled {
        (colours.disabled, colours.disabled)
    } else if let Some(pair) = explicit {
        pair
    } else if matches!(kind, ButtonKind::Primary | ButtonKind::Highlighted) {
        (ink, ink)
    } else {
        (colours.text, colours.accent)
    }
}

/// A theme icon `size` px square in `colour`, greyed when `disabled`; `None` without an icon bridge.
pub fn icon_element(
    role: &str,
    size: f32,
    colour: Colour,
    disabled: bool,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    let bridge = IconBridge::try_global(cx)?;
    let theme = crate::theme_bridge::active_theme(cx);
    let icons = IconColours::from_theme(&theme);
    let (ink, accent) = if disabled {
        (icons.disabled, icons.disabled)
    } else {
        (colour, icons.accent)
    };
    let rtl = program_direction(cx).is_rtl();
    bridge
        .icon_element(role, px(size), ink, accent, rtl, window)
        .map(IntoElement::into_any_element)
}

/// The theme icon of `role`, `size` px square, or an empty box of that size without an icon bridge.
pub fn theme_icon(role: &str, size: f32, enabled: bool, window: &Window, cx: &App) -> AnyElement {
    let theme = crate::theme_bridge::active_theme(cx);
    icon_element(role, size, theme.roles.text(), !enabled, window, cx)
        .unwrap_or_else(|| empty_icon(size))
}

/// [`theme_icon`] in explicit colours.
pub fn tinted_icon(
    role: &str,
    size: f32,
    ink: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let rtl = program_direction(cx).is_rtl();
    IconBridge::try_global(cx)
        .and_then(|bridge| bridge.icon_element(role, px(size), ink, accent, rtl, window))
        .map_or_else(|| empty_icon(size), IntoElement::into_any_element)
}

fn empty_icon(size: f32) -> AnyElement {
    div().size(px(size)).flex_none().into_any_element()
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colours = ControlColours::active(cx);
        let ButtonLook {
            base,
            hover,
            down,
            border,
            hover_border,
            ink,
            bold,
        } = look(self.kind, self.checked, self.disabled, &colours);
        let radius = px(BUTTON_RADIUS);
        let left_radius = if self.joined.left { px(0.0) } else { radius };
        let right_radius = if self.joined.right { px(0.0) } else { radius };
        let group: SharedString = format!("hikari-button-{:?}", self.id).into();
        let id_for_focus = self.id.clone();
        let space = space_held(&self.id, window, cx);
        let base = if *space.read(cx) { down.or(base) } else { base };
        let icon_only = self.label.is_empty() && self.icon.is_some();

        let dir = program_direction(cx);
        let edge = if border.is_some() { 1.0 } else { 0.0 };
        let mut face = div()
            .id("face")
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_center()
            .gap(px(LABEL_SPACING))
            .size_full()
            .px(px(self.side_padding - edge))
            .when(self.menu.is_some(), |face| {
                let room = px(12.0 + MenuChevron::WIDTH + 8.0 - edge);
                if dir.is_rtl() {
                    face.pl(room)
                } else {
                    face.pr(room)
                }
            })
            .py(px(3.0))
            .rounded_tl(left_radius)
            .rounded_bl(left_radius)
            .rounded_tr(right_radius)
            .rounded_br(right_radius)
            .bg(base.map_or_else(transparent, rgba))
            .text_color(rgba(ink))
            .whitespace_nowrap()
            .overflow_hidden();
        if bold {
            face = face.font_weight(FontWeight::SEMIBOLD);
        }
        if self.struck {
            face = face.line_through();
        }
        if let Some(border) = border {
            face = face.border_1().border_color(rgba(border));
        }
        if hover.is_some() || hover_border.is_some() {
            face = face.group_hover(group.clone(), move |mut s| {
                if let Some(hover) = hover {
                    s = s.bg(rgba(hover));
                }
                if let Some(hover_border) = hover_border {
                    s = s.border_1().border_color(rgba(hover_border));
                }
                s
            });
        }
        if let Some(down) = down {
            face = face.group_active(group.clone(), move |mut s| {
                s = s.bg(rgba(down));
                if let Some(hover_border) = hover_border {
                    s = s.border_1().border_color(rgba(hover_border));
                }
                s
            });
        }
        if self.joined.left && self.kind == ButtonKind::Primary && !self.disabled {
            let divider = if colours.high_contrast {
                colours.on_accent
            } else {
                with_opacity(colours.on_accent, 0.30)
            };
            face = face.relative().child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(1.0))
                    .bg(rgba(divider)),
            );
        }
        if let Some(role) = &self.icon {
            let (icon_ink, icon_accent) =
                button_icon_colours(self.kind, self.disabled, ink, &colours, self.icon_colours);
            face = match self.icon_colours.filter(|_| !self.disabled) {
                Some(_) => face.child(tinted_icon(role, ICON, icon_ink, icon_accent, window, cx)),
                None => face.children(IconBridge::try_global(cx).and_then(|bridge| {
                    let rtl = program_direction(cx).is_rtl();
                    bridge
                        .icon_element(role, px(ICON), icon_ink, icon_accent, rtl, window)
                        .map(IntoElement::into_any_element)
                })),
            };
        }
        face = if self.opens_list {
            face.gap(px(4.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(self.label.clone()),
                )
                .children(icon_element(
                    "chevron-down",
                    LIST_CHEVRON,
                    ink,
                    self.disabled,
                    window,
                    cx,
                ))
        } else if let Some(content) = self.content {
            face.child(content)
        } else if icon_only {
            face
        } else if self.elide {
            face.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.label.clone()),
            )
        } else {
            face.child(self.label.clone())
        };

        let mut button = div()
            .id(self.id)
            .group(group)
            .map(|button| match self.aria_label {
                Some(name) if self.opens_list => {
                    button.a11y_combobox(name, self.label.clone(), false)
                }
                Some(label) => button.a11y_button(label),
                None if icon_only => button.a11y_button(self.tooltip.clone().unwrap_or_default()),
                None => button.a11y_button(self.label.clone()),
            })
            .when_some(self.aria_description, |button, description| {
                button.aria_description(description)
            })
            .h(px(match self.height {
                Some(height) => height,
                None if icon_only => ICON + 6.0,
                None => button_height(window, cx),
            }))
            .when(self.opens_list, |button| button.w_full())
            .min_w(px(if self.elide || icon_only || self.opens_list {
                0.0
            } else {
                self.min_width
            }))
            .when(!self.elide, |button| button.flex_shrink_0())
            .rounded(radius)
            .child(face);
        if let Some((name, open)) = self.menu {
            let divider = if self.disabled {
                colours.disabled
            } else if colours.high_contrast {
                ink
            } else {
                with_opacity(ink, 0.28)
            };
            let chevron = MenuChevron {
                id: id_for_focus.clone(),
                name,
                ink: if self.disabled { colours.disabled } else { ink },
                divider,
                hover: (!self.disabled).then_some(colours.hover),
                disabled: self.disabled,
                open,
            };
            button = chevron.add_to(button, dir, window, cx);
        }
        if self.disabled {
            return with_tooltip(button, self.tooltip);
        }
        if self.focusable {
            let mut focus = control_focus(&id_for_focus, self.focus, true, window, cx);
            if let Some(index) = self.tab_index {
                focus = focus.tab_index(index);
            }
            if tab_focused(&focus, window, cx) {
                button = button.child(focus_outline(BUTTON_RADIUS, 0.0, &colours));
            }
            note_push_button(&focus, window, cx);
            button = button.track_focus(&focus);
        }
        if let Some(handler) = self.on_click {
            let on_space = Rc::clone(&handler);
            button = space_activates(
                button,
                space,
                Rc::new(move |window, cx| on_space(&keyboard_click(), window, cx)),
            )
            .on_click(move |event, window, cx| {
                if !is_space_click(event) {
                    handler(event, window, cx);
                }
            });
        }
        with_tooltip(button, self.tooltip)
    }
}

struct MenuChevron {
    id: ElementId,
    name: SharedString,
    ink: Colour,
    divider: Colour,
    hover: Option<Colour>,
    disabled: bool,
    open: MenuOpener,
}

impl MenuChevron {
    const WIDTH: f32 = 20.0;

    fn add_to(
        self,
        button: Stateful<Div>,
        dir: LayoutDirection,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let bounds = window.use_keyed_state((self.id.clone(), "menu-anchor"), cx, |_, _| {
            Bounds::<Pixels>::default()
        });
        let at_end = |part: Div, inset: f32| {
            if dir.is_rtl() {
                part.left(px(inset))
            } else {
                part.right(px(inset))
            }
        };
        let recorder = bounds.clone();
        let radius = px(BUTTON_RADIUS);
        let mut chevron = at_end(div(), 0.0)
            .id((self.id, "menu"))
            .a11y_button(self.name)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(Self::WIDTH))
            .map(|c| {
                if dir.is_rtl() {
                    c.rounded_l(radius)
                } else {
                    c.rounded_r(radius)
                }
            })
            .flex()
            .items_center()
            .justify_center()
            .children(icon_element(
                "chevron-down",
                ICON,
                self.ink,
                self.disabled,
                window,
                cx,
            ));
        if self.disabled {
            return button.child(chevron);
        }
        if let Some(hover) = self.hover {
            chevron = chevron.hover(move |s| s.bg(rgba(hover)));
        }
        let on_key = Rc::clone(&self.open);
        let key_bounds = bounds.clone();
        chevron = chevron
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                let anchor = *bounds.read(cx);
                (self.open)(anchor, window, cx);
            });
        button
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if keystroke.key == "down" && keystroke.modifiers.alt {
                    let anchor = *key_bounds.read(cx);
                    on_key(anchor, window, cx);
                    cx.stop_propagation();
                }
            })
            .child(
                canvas(
                    move |bounds, _, cx| recorder.update(cx, |anchor, _| *anchor = bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                at_end(div(), Self::WIDTH)
                    .absolute()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(1.0))
                    .bg(rgba(self.divider)),
            )
            .child(chevron)
    }
}

/// A push button for the caller to draw, as qt-final's `Button`s with their own `background` are,
/// with whether its focus outline shows.
pub fn drawn_button(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, bool) {
    let id = id.into();
    let focus = control_focus(&id, None, true, window, cx);
    drawn_button_with_focus(id, &focus, name, on_click, window, cx)
}

/// [`drawn_button`] with the caller's own focus handle.
pub fn drawn_button_with_focus(
    id: impl Into<ElementId>,
    focus: &FocusHandle,
    name: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, bool) {
    let id = id.into();
    let outlined = tab_focused(focus, window, cx);
    note_push_button(focus, window, cx);
    let space = space_held(&id, window, cx);
    let on_click = Rc::new(on_click);
    let on_space = Rc::clone(&on_click);
    let button = div().id(id).track_focus(focus).a11y_button(name.into());
    let button = space_activates(
        button,
        space,
        Rc::new(move |window, cx| on_space(&keyboard_click(), window, cx)),
    )
    .on_click(move |event, window, cx| {
        if !is_space_click(event) {
            on_click(event, window, cx);
        }
    });
    (button, outlined)
}

fn keyboard_click() -> ClickEvent {
    ClickEvent::Keyboard(KeyboardClickEvent {
        button: KeyboardButton::Space,
        bounds: Bounds::default(),
    })
}

/// What fills a [`ToolButton`] that isn't disabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolFill {
    #[default]
    None,
    /// The accent colour, for the main action of a toolbar.
    Accent,
    /// The raised colour with a border.
    Raised,
}

/// qt-final's `IconToolButton`: a 24 px square tool button showing one icon.
#[derive(IntoElement)]
pub struct ToolButton {
    id: ElementId,
    icon: SharedString,
    label: SharedString,
    tip: Option<SharedString>,
    fill: ToolFill,
    icon_size: f32,
    side: Option<f32>,
    height: Option<f32>,
    checked: bool,
    toggles: bool,
    disabled: bool,
    focus: Option<FocusHandle>,
    focusable: bool,
    on_click: Option<ClickHandler>,
}

impl ToolButton {
    pub fn new(
        id: impl Into<ElementId>,
        icon: impl Into<SharedString>,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            label: label.into(),
            tip: None,
            fill: ToolFill::None,
            icon_size: ICON,
            side: None,
            height: None,
            checked: false,
            toggles: false,
            disabled: false,
            focus: None,
            focusable: true,
            on_click: None,
        }
    }

    /// Qt's `focusPolicy: Qt.NoFocus`: clickable, never focused.
    pub fn no_focus(mut self) -> Self {
        self.focusable = false;
        self
    }

    pub fn fill(mut self, fill: ToolFill) -> Self {
        self.fill = fill;
        self
    }

    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = size;
        self
    }

    /// Qt's `implicitWidth` and `implicitHeight`, for a button smaller than a control row.
    pub fn side(mut self, side: f32) -> Self {
        self.side = Some(side);
        self
    }

    /// Qt's `implicitHeight`, for a button that isn't square.
    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    /// Tooltip text, when it isn't the accessible name.
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Checked while `on`, and says so to screen readers.
    pub fn toggle(mut self, on: bool) -> Self {
        self.toggles = true;
        self.checked(on)
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ToolButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let fill = if self.disabled {
            ToolFill::None
        } else {
            self.fill
        };
        let base = match fill {
            ToolFill::None => (self.checked && !self.disabled).then_some(c.select),
            ToolFill::Accent => Some(c.accent),
            ToolFill::Raised => Some(c.raised),
        };
        let side = self
            .side
            .unwrap_or_else(|| (self.icon_size + 8.0).max(CONTROL_HEIGHT));
        let focus_id = self.id.clone();
        let space = space_held(&self.id, window, cx);
        let base = if *space.read(cx) && !self.disabled {
            Some(over(c.pressed, base))
        } else {
            base
        };
        let mut button = div()
            .id(self.id)
            .a11y_button(self.label.clone())
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .w(px(side))
            .h(px(self.height.unwrap_or(side)))
            .rounded(px(BUTTON_RADIUS))
            .bg(base.map_or_else(transparent, rgba));
        if self.toggles {
            button = button.aria_toggled(self.checked.into());
        }
        if c.high_contrast && !self.disabled && self.checked {
            button = button.border_1().border_color(rgba(c.accent));
        }
        if fill == ToolFill::Raised {
            button = button.border_1().border_color(rgba(c.button_border()));
        }
        if fill == ToolFill::Accent {
            let hover = darker(c.accent, if c.dark { 1.08 } else { 1.12 });
            let down = darker(c.accent, if c.dark { 1.20 } else { 1.28 });
            button = button
                .hover(move |s| s.bg(rgba(hover)))
                .active(move |s| s.bg(rgba(down)));
        } else if !self.disabled {
            let hover = over(c.hover, base);
            let down = over(c.pressed, base);
            let hover_border = if fill == ToolFill::Raised {
                Some(c.button_border_hover())
            } else if c.high_contrast && !self.checked {
                Some(c.line)
            } else {
                None
            };
            button = button
                .hover(move |s| {
                    let s = s.bg(rgba(hover));
                    match hover_border {
                        Some(border) => s.border_1().border_color(rgba(border)),
                        None => s,
                    }
                })
                .active(move |s| s.bg(rgba(down)));
        }
        button = if fill == ToolFill::Accent {
            let ink = c.on_accent;
            button.child(tinted_icon(
                &self.icon,
                self.icon_size,
                ink,
                ink,
                window,
                cx,
            ))
        } else {
            button.children(icon_element(
                &self.icon,
                self.icon_size,
                c.text,
                self.disabled,
                window,
                cx,
            ))
        };
        if !self.disabled && self.focusable {
            let focus = control_focus(&focus_id, self.focus, true, window, cx);
            if tab_focused(&focus, window, cx) {
                button = button.child(focus_outline(BUTTON_RADIUS, 0.0, &c));
            }
            note_push_button(&focus, window, cx);
            button = button.track_focus(&focus);
        }
        if !self.disabled
            && let Some(handler) = self.on_click
        {
            let on_space = Rc::clone(&handler);
            button = space_activates(
                button,
                space,
                Rc::new(move |window, cx| on_space(&keyboard_click(), window, cx)),
            )
            .on_click(move |event, window, cx| {
                if !is_space_click(event) {
                    handler(event, window, cx);
                }
            });
        }
        with_tooltip(button, self.tip.or(Some(self.label)))
    }
}

/// qt-final's `LinkButton`: accent text, underlined on hover, with an optional 14 px icon.
#[derive(IntoElement)]
pub struct LinkButton {
    id: ElementId,
    label: SharedString,
    icon: Option<SharedString>,
    on_click: Option<ClickHandler>,
}

impl LinkButton {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        self.icon = Some(role.into());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for LinkButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let focus = control_focus(&self.id, None, true, window, cx);
        let ring = tab_focused(&focus, window, cx);
        let space = space_held(&self.id, window, cx);
        let mut link = div()
            .id(self.id)
            .role(gpui::accesskit::Role::Link)
            .aria_label(self.label.clone())
            .track_focus(&focus)
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .p(px(2.0))
            .text_color(rgba(c.accent))
            .cursor_pointer()
            .hover(|s| s.underline())
            .when(ring, |link| link.child(focus_outline(0.0, 0.0, &c)));
        if let Some(role) = &self.icon
            && let Some(icon) = icon_element(role, 14.0, c.accent, false, window, cx)
        {
            link = link.child(icon);
        }
        link = link.child(self.label);
        if let Some(handler) = self.on_click {
            let on_space = Rc::clone(&handler);
            link = space_activates(
                link,
                space,
                Rc::new(move |window, cx| on_space(&keyboard_click(), window, cx)),
            )
            .on_click(move |event, window, cx| {
                if !is_space_click(event) {
                    handler(event, window, cx);
                }
            });
        }
        link
    }
}

#[cfg(test)]
mod tests {
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

    use super::*;

    #[test]
    fn accent_buttons_paint_icon_accent_with_on_accent_ink() {
        let picks = ThemePicks::default();
        for builtin in BuiltinTheme::ALL {
            let colours = ControlColours::from_theme(&builtin_resolved(builtin, &picks));
            for kind in [ButtonKind::Primary, ButtonKind::Highlighted] {
                let button_look = look(kind, false, false, &colours);
                let (icon_ink, icon_accent) =
                    button_icon_colours(kind, false, button_look.ink, &colours, None);
                assert_eq!(button_look.base, Some(colours.accent));
                assert_eq!(icon_ink, colours.on_accent);
                assert_eq!(icon_accent, colours.on_accent);
                assert_ne!(Some(icon_accent), button_look.base);
            }

            let normal_look = look(ButtonKind::Normal, false, false, &colours);
            assert_eq!(
                button_icon_colours(ButtonKind::Normal, false, normal_look.ink, &colours, None),
                (colours.text, colours.accent),
            );

            let disabled_look = look(ButtonKind::Primary, false, true, &colours);
            assert_eq!(
                button_icon_colours(ButtonKind::Primary, true, disabled_look.ink, &colours, None),
                (colours.disabled, colours.disabled),
            );

            for kind in [
                ButtonKind::Normal,
                ButtonKind::Primary,
                ButtonKind::Highlighted,
                ButtonKind::QuietPrimary,
                ButtonKind::Danger,
                ButtonKind::Flat,
            ] {
                let state = look(kind, false, false, &colours);
                let surface = state.base.unwrap_or(colours.panel);
                assert!(
                    state.ink.contrast_ratio(surface) >= 4.5,
                    "{builtin:?} {kind:?}: resting button ink must meet 4.5:1 contrast"
                );
                if let Some(hover) = state.hover {
                    let hover_surface = over(hover, Some(colours.panel));
                    assert!(
                        state.ink.contrast_ratio(hover_surface) >= 4.5,
                        "{builtin:?} {kind:?}: hovered button ink must meet 4.5:1 contrast"
                    );
                }
            }
        }
    }
}
