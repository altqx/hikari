use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, App, Bounds, ClickEvent, ElementId, Entity, FocusHandle, IntoElement,
    KeyDownEvent, Pixels, RenderOnce, SharedString, Window, accesskit, anchored, canvas, deferred,
    div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_settings::Tier;
use hikari_theme::IconBridge;

use super::button::{Button, ToolButton, icon_element};
use super::focus::{
    control_focus, is_space_click, note_push_button, space_activates, space_held, tab_focused,
};
use super::style::{
    CONTROL_HEIGHT, ControlColours, ICON, INDICATOR, LABEL_SPACING, POPUP_RADIUS, RADIUS,
    button_height, darker, focus_outline, offset_shadow, over, paint_check_mark, rgba, transparent,
};
use super::tooltip::with_tooltip;
use crate::adapters::I18nEntity;
use crate::i18n_layout::LocaleDirectionExt as _;

pub type TierHandler = Rc<dyn Fn(Tier, &mut Window, &mut App)>;

type WindowAction = Rc<dyn Fn(&mut Window, &mut App)>;

struct TierPopup {
    open: bool,
    bounds: Option<Bounds<Pixels>>,
}

struct TierMenuState {
    focus: FocusHandle,
    highlighted: Option<usize>,
    focused: bool,
}

/// qt-final's `TierSaveButton`: saves to the remembered tier, with an arrow that picks the tier.
/// Without a project it is a plain button that saves to [`Tier::Mine`]. Callers persist the tier.
#[derive(IntoElement)]
pub struct TierSaveButton {
    id: ElementId,
    i18n: Entity<I18nEntity>,
    plain_text: SharedString,
    tier: Tier,
    has_project: bool,
    icon: Option<SharedString>,
    disabled: bool,
    on_save: Option<TierHandler>,
    on_tier_change: Option<TierHandler>,
}

impl TierSaveButton {
    pub fn new(
        id: impl Into<ElementId>,
        i18n: &Entity<I18nEntity>,
        plain_text: impl Into<SharedString>,
        tier: Tier,
        has_project: bool,
    ) -> Self {
        Self {
            id: id.into(),
            i18n: i18n.clone(),
            plain_text: plain_text.into(),
            tier,
            has_project,
            icon: None,
            disabled: false,
            on_save: None,
            on_tier_change: None,
        }
    }

    /// The icon-only form of a tool strip; `plain_text` is then its hover name.
    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        let role = role.into();
        self.icon = (!role.is_empty()).then_some(role);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Called with the effective tier when the face is activated.
    pub fn on_save(mut self, f: impl Fn(Tier, &mut Window, &mut App) + 'static) -> Self {
        self.on_save = Some(Rc::new(f));
        self
    }

    /// Called when the user picks a tier in the menu; picking doesn't save.
    pub fn on_tier_change(mut self, f: impl Fn(Tier, &mut Window, &mut App) + 'static) -> Self {
        self.on_tier_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for TierSaveButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let effective_tier = if self.has_project {
            self.tier
        } else {
            Tier::Mine
        };
        let dir = self.i18n.read(cx).direction();
        let face_id = ElementId::from((self.id.clone(), "face"));
        let on_save = self.on_save;
        let save = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            if let Some(on_save) = &on_save {
                on_save(effective_tier, window, cx);
            }
        };
        let is_icon = self.icon.is_some();
        let face = if let Some(role) = self.icon {
            let name = if self.has_project {
                let mut args = FluentArgs::new();
                args.set("arg1", &*self.plain_text);
                let key = match effective_tier {
                    Tier::Project => "main-window-in-the-project",
                    Tier::Mine => "main-window-in-yours",
                };
                SharedString::from(self.i18n.read(cx).format(key, &args))
            } else {
                self.plain_text
            };
            ToolButton::new(face_id, role, name)
                .disabled(self.disabled)
                .on_click(save)
                .into_any_element()
        } else {
            let label = if self.has_project {
                TierTexts::save(self.i18n.read(cx)).of(effective_tier)
            } else {
                self.plain_text
            };
            Button::new(face_id, label)
                .primary()
                .disabled(self.disabled)
                .on_click(save)
                .into_any_element()
        };

        let arrow = self.has_project.then(|| {
            let mut arrow = TierSaveArrow::new((self.id.clone(), "arrow"), &self.i18n, self.tier)
                .disabled(self.disabled);
            arrow.primary = !is_icon;
            arrow.on_tier_change = self.on_tier_change;
            arrow
        });
        div()
            .id(self.id)
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(1.0))
            .child(face)
            .children(arrow)
    }
}

/// The words of a tier menu: its two rows and the name of the button that opens it.
#[derive(Clone)]
struct TierTexts {
    project: SharedString,
    mine: SharedString,
    title: SharedString,
}

impl TierTexts {
    fn save(i18n: &I18nEntity) -> Self {
        let get = |key: &str| SharedString::from(i18n.get(key).into_owned());
        Self {
            project: get("main-window-save-to-project"),
            mine: get("main-window-save-to-yours"),
            title: get("main-window-where-to-save"),
        }
    }

    fn of(&self, tier: Tier) -> SharedString {
        match tier {
            Tier::Project => self.project.clone(),
            Tier::Mine => self.mine.clone(),
        }
    }
}

/// The narrow arrow beside a save button that opens a [`TierSaveMenu`] under itself. Show it only
/// with a project.
#[derive(IntoElement)]
pub struct TierSaveArrow {
    id: ElementId,
    i18n: Entity<I18nEntity>,
    tier: Tier,
    texts: Option<TierTexts>,
    primary: bool,
    disabled: bool,
    on_tier_change: Option<TierHandler>,
}

impl TierSaveArrow {
    pub fn new(id: impl Into<ElementId>, i18n: &Entity<I18nEntity>, tier: Tier) -> Self {
        Self {
            id: id.into(),
            i18n: i18n.clone(),
            tier,
            texts: None,
            primary: false,
            disabled: false,
            on_tier_change: None,
        }
    }

    /// Replaces "Save to project", "Save to yours" and the arrow's name "Where to save".
    pub fn texts(
        mut self,
        project: impl Into<SharedString>,
        mine: impl Into<SharedString>,
        title: impl Into<SharedString>,
    ) -> Self {
        self.texts = Some(TierTexts {
            project: project.into(),
            mine: mine.into(),
            title: title.into(),
        });
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_tier_change(mut self, f: impl Fn(Tier, &mut Window, &mut App) + 'static) -> Self {
        self.on_tier_change = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for TierSaveArrow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let enabled = !self.disabled;
        let texts = self
            .texts
            .unwrap_or_else(|| TierTexts::save(self.i18n.read(cx)));
        let popup =
            window.use_keyed_state(ElementId::from((self.id.clone(), "popup")), cx, |_, _| {
                TierPopup {
                    open: false,
                    bounds: None,
                }
            });
        let open = enabled && popup.read(cx).open;
        let arrow_id = self.id.clone();
        let arrow_focus = enabled.then(|| control_focus(&arrow_id, None, true, window, cx));
        let arrow_ring = arrow_focus
            .as_ref()
            .is_some_and(|f| tab_focused(f, window, cx));
        let space = space_held(&arrow_id, window, cx);
        let space_down = enabled && *space.read(cx);

        let recorder = popup.clone();
        let mut arrow = div()
            .id(arrow_id)
            .a11y_button(texts.title.clone())
            .aria_expanded(open)
            .a11y_synthetic_children(move |builder| {
                let node = builder.parent_node();
                node.set_has_popup(accesskit::HasPopup::Menu);
                if !enabled {
                    node.set_disabled();
                }
            })
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        recorder.update(cx, |p, _| p.bounds = Some(bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );

        if !self.primary {
            let base = space_down.then(|| over(c.pressed, None));
            arrow = arrow
                .w(px(18.0))
                .h(px(CONTROL_HEIGHT))
                .rounded(px(RADIUS))
                .bg(base.map_or_else(transparent, rgba));
            if enabled {
                let hover = c.hover;
                let down = c.pressed;
                let line = c.line;
                let hc = c.high_contrast;
                arrow = arrow
                    .hover(move |s| {
                        let s = s.bg(rgba(hover));
                        if hc {
                            s.border_1().border_color(rgba(line))
                        } else {
                            s
                        }
                    })
                    .active(move |s| s.bg(rgba(down)));
            }
            if let Some(icon) = icon_element("chevron-down", 12.0, c.text, !enabled, window, cx) {
                arrow = arrow.child(icon);
            }
        } else {
            arrow = arrow
                .w(px(26.0))
                .h(px(button_height(window, cx)))
                .rounded(px(RADIUS));
            if enabled {
                let hover = darker(c.accent, if c.dark { 1.1 } else { 1.15 });
                let down = darker(c.accent, if c.dark { 1.25 } else { 1.35 });
                let base = if space_down { down } else { c.accent };
                arrow = arrow
                    .bg(rgba(base))
                    .hover(move |s| s.bg(rgba(hover)))
                    .active(move |s| s.bg(rgba(down)));
            } else {
                arrow = arrow
                    .bg(transparent())
                    .border_1()
                    .border_color(rgba(c.line));
            }
            if let Some(icon) = icon_element("chevron-down", ICON, c.on_accent, false, window, cx) {
                arrow = arrow.child(icon);
            }
        }

        if let Some(focus) = &arrow_focus {
            if arrow_ring {
                let radius = if self.primary { 0.0 } else { RADIUS };
                arrow = arrow.child(focus_outline(radius, 0.0, &c));
            }
            note_push_button(focus, window, cx);
            arrow = arrow.track_focus(focus);
        }

        if enabled {
            let toggle: WindowAction = {
                let popup = popup.clone();
                Rc::new(move |window, cx| {
                    popup.update(cx, |p, cx| {
                        p.open = !p.open;
                        cx.notify();
                    });
                    window.refresh();
                })
            };
            let on_space = Rc::clone(&toggle);
            let on_click = Rc::clone(&toggle);
            arrow = space_activates(arrow, space, on_space).on_click(move |event, window, cx| {
                if !is_space_click(event) {
                    on_click(window, cx);
                }
            });
        }

        let holder = div()
            .flex_shrink_0()
            .child(with_tooltip(arrow, Some(texts.title.clone())));
        if open && let Some(anchor) = popup.read(cx).bounds {
            let closer = popup.clone();
            let return_focus = arrow_focus.clone();
            let dismiss: WindowAction = Rc::new(move |window, cx| {
                closer.update(cx, |p, cx| {
                    p.open = false;
                    cx.notify();
                });
                if let Some(focus) = &return_focus {
                    window.focus(focus, cx);
                }
                window.refresh();
            });
            return holder.child(TierSaveMenu {
                id: ElementId::from((self.id, "menu")),
                anchor,
                i18n: self.i18n,
                tier: self.tier,
                texts: Some(texts),
                on_tier_change: self.on_tier_change,
                on_dismiss: dismiss,
            });
        }
        holder
    }
}

/// qt-final's `TierSaveMenu`: two rows that pick a tier. Render it while your button's menu is open,
/// with `anchor` the button's bounds in the window; `on_dismiss` closes it.
#[derive(IntoElement)]
pub struct TierSaveMenu {
    id: ElementId,
    anchor: Bounds<Pixels>,
    i18n: Entity<I18nEntity>,
    tier: Tier,
    texts: Option<TierTexts>,
    on_tier_change: Option<TierHandler>,
    on_dismiss: WindowAction,
}

impl TierSaveMenu {
    const TIERS: [Tier; 2] = [Tier::Project, Tier::Mine];
    const MIN_WIDTH: f32 = 200.0;
    const ITEM_PADDING: f32 = 6.0;

    pub fn new(
        id: impl Into<ElementId>,
        anchor: Bounds<Pixels>,
        i18n: &Entity<I18nEntity>,
        tier: Tier,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            anchor,
            i18n: i18n.clone(),
            tier,
            texts: None,
            on_tier_change: None,
            on_dismiss: Rc::new(on_dismiss),
        }
    }

    pub fn on_tier_change(mut self, f: impl Fn(Tier, &mut Window, &mut App) + 'static) -> Self {
        self.on_tier_change = Some(Rc::new(f));
        self
    }
}

fn check_box(checked: bool, lit: bool, c: &ControlColours) -> AnyElement {
    let border = match (checked, lit) {
        (true, true) => c.on_accent,
        (true, false) => c.accent,
        (false, _) => c.control,
    };
    let tick = rgba(c.on_accent);
    div()
        .relative()
        .flex_shrink_0()
        .size(px(INDICATOR))
        .rounded(px(3.0))
        .bg(rgba(if checked { c.accent } else { c.field }))
        .border_1()
        .border_color(rgba(border))
        .when(checked, |boxed| {
            boxed.child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint_check_mark(window, bounds.origin, 1.0, tick),
                )
                .absolute()
                .top(px(-1.0))
                .left(px(-1.0))
                .size(px(INDICATOR)),
            )
        })
        .into_any_element()
}

fn row_icon(
    role: &str,
    lit: bool,
    c: &ControlColours,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    if !lit {
        return icon_element(role, ICON, c.text, false, window, cx);
    }
    IconBridge::try_global(cx)?
        .icon_element(role, px(ICON), c.on_accent, c.on_accent, false, window)
        .map(IntoElement::into_any_element)
}

impl RenderOnce for TierSaveMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = self.i18n.read(cx).direction();
        let texts = self
            .texts
            .unwrap_or_else(|| TierTexts::save(self.i18n.read(cx)));
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| TierMenuState {
            focus: cx.focus_handle(),
            highlighted: None,
            focused: false,
        });
        let (focus, highlighted, focused) = {
            let s = state.read(cx);
            (s.focus.clone(), s.highlighted, s.focused)
        };
        if !focused {
            let first_focus = focus.clone();
            window.defer(cx, move |window, cx| window.focus(&first_focus, cx));
            state.update(cx, |s, _| s.focused = true);
        }

        let pick: TierHandler = {
            let on_choose = self.on_tier_change.clone();
            let on_dismiss = Rc::clone(&self.on_dismiss);
            Rc::new(move |chosen, window, cx| {
                on_dismiss(window, cx);
                if let Some(choose) = &on_choose {
                    choose(chosen, window, cx);
                }
            })
        };

        let key_state = state.clone();
        let key_pick = Rc::clone(&pick);
        let key_dismiss = Rc::clone(&self.on_dismiss);
        let outside = Rc::clone(&self.on_dismiss);
        let anchor = self.anchor;

        let mut menu = div()
            .id(self.id.clone())
            .a11y_menu(texts.title.clone())
            .track_focus(&focus)
            .occlude()
            .child(crate::covers_web_views())
            .min_w(px(Self::MIN_WIDTH))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(c.line))
            .rounded(px(POPUP_RADIUS))
            .flex()
            .flex_col()
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let now = key_state.read(cx).highlighted;
                let next = match event.keystroke.key.as_str() {
                    "escape" => {
                        key_dismiss(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    "enter" | "space" => {
                        if let Some(index) = now {
                            key_pick(Self::TIERS[index], window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    "down" => usize::from(now == Some(0)),
                    "up" => usize::from(now != Some(1)),
                    "home" => 0,
                    "end" => 1,
                    _ => return,
                };
                key_state.update(cx, |s, _| s.highlighted = Some(next));
                cx.stop_propagation();
                window.refresh();
            })
            .on_mouse_down_out(move |event, window, cx| {
                outside(window, cx);
                if anchor.contains(&event.position) {
                    cx.stop_propagation();
                }
            });
        if !c.high_contrast {
            menu = menu.shadow(offset_shadow(c.shadow(), 0.2));
        }

        for (index, tier) in Self::TIERS.into_iter().enumerate() {
            let icon_role = match tier {
                Tier::Project => "project",
                Tier::Mine => "mine",
            };
            let label = texts.of(tier);
            let checked = self.tier == tier;
            let lit = highlighted == Some(index);
            let hover_state = state.clone();
            let row_pick = Rc::clone(&pick);
            menu = menu.child(
                div()
                    .id(ElementId::from((self.id.clone(), format!("row-{index}"))))
                    .a11y_menu_item(label.clone(), None, Some(checked), false)
                    .aria_selected(lit)
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .p(px(Self::ITEM_PADDING))
                    .gap(px(LABEL_SPACING))
                    .text_color(rgba(if lit { c.on_accent } else { c.text }))
                    .when(lit, |row| row.bg(rgba(c.accent)))
                    .whitespace_nowrap()
                    .on_hover(move |hovered: &bool, window, cx| {
                        if *hovered {
                            hover_state.update(cx, |s, _| s.highlighted = Some(index));
                            window.refresh();
                        }
                    })
                    .on_click(move |_, window, cx| row_pick(tier, window, cx))
                    .child(check_box(checked, lit, &c))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(ICON))
                            .children(row_icon(icon_role, lit, &c, window, cx)),
                    )
                    .child(div().h(px(ICON)).line_height(px(ICON)).child(label)),
            );
        }

        deferred(
            anchored()
                .attach(self.anchor, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .snap_to_window()
                .child(menu),
        )
        .with_priority(1)
    }
}
