use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, ElementId, Entity, FocusHandle, IntoElement, MouseButton, Pixels,
    Point, Render, SharedString, Stateful, Subscription, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::controls::{
    ControlColours, control_focus, focus_as_tab, focus_outline, pressable,
};
use hikari_shell::{
    ContextMenuSpec, HotkeyWindow, I18nHandle, KeymapHandle, LiteralMenuItem, LocaleChanged,
};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{Family, family_info, rail_order};

use crate::controller::VisualToolsController;
use crate::views::{VisualToolRailLayout, family_tooltip_ftl, translate};
use crate::widgets::{
    BoundsCell, MenuButton, Palette, beside, bounds_probe, click_menu_button, tip_builder,
    tool_button,
};

pub(crate) type SharedHint = Rc<RefCell<SharedString>>;

pub const fn family_icon_role(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "tool-crosshair",
        Family::Position => "tool-position",
        Family::Move => "tool-move",
        Family::Scale => "tool-scale",
        Family::RotationZ => "tool-rotate-z",
        Family::RotationXY => "tool-rotate-xy",
        Family::RectangleClip => "tool-clip-rect",
        Family::VectorClip => "tool-clip-vector",
        Family::Drawing => "tool-drawing",
        Family::PositionShifter => "tool-move-all",
        Family::Hydra => "tool-all-tags",
        Family::Perspective => "tool-perspective",
        Family::Gradient => "tool-gradient",
        Family::TextOnPath => "tool-text-on-path",
    }
}

pub(crate) fn family_name(family: Family, cx: &App) -> SharedString {
    translate(cx, family_tooltip_ftl(family))
}

pub(crate) fn bound_keys(symbol: &str, cx: &App) -> String {
    cx.try_global::<KeymapHandle>()
        .and_then(|k| {
            k.0.read(cx)
                .display_shortcut_for(symbol, Some(HotkeyWindow::Video))
        })
        .unwrap_or_default()
}

pub(crate) fn observe_visual_sources<V: 'static>(
    tools: &Entity<VisualToolsController>,
    cx: &mut Context<V>,
) -> Vec<Subscription> {
    let mut subs = vec![cx.observe(tools, |_, _, cx| cx.notify())];
    if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
        subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
    }
    if let Some(keys) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
        subs.push(cx.observe(&keys, |_, _, cx| cx.notify()));
    }
    subs
}

/// Vertical icon rail of the 14 visual tool families beside the video stage, folding the
/// tools that do not fit under a "More tools" menu.
pub struct VisualToolRail {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
    area: BoundsCell,
    more: BoundsCell,
    more_menu: MenuButton,
    hint: SharedHint,
}

impl VisualToolRail {
    pub fn new(tools: Entity<VisualToolsController>) -> Self {
        Self::with_hint(tools, SharedHint::default())
    }

    pub(crate) fn with_hint(tools: Entity<VisualToolsController>, hint: SharedHint) -> Self {
        Self {
            tools,
            subs: None,
            area: Rc::new(Cell::new(Bounds::default())),
            more: Rc::new(Cell::new(Bounds::default())),
            more_menu: MenuButton::default(),
            hint,
        }
    }

    fn folded_tools(&self, at: Point<Pixels>, folded: &[Family], cx: &App) -> ContextMenuSpec {
        let active = self.tools.read(cx).active_family();
        let rows = folded
            .iter()
            .enumerate()
            .map(|(row, &family)| {
                LiteralMenuItem::new("", family_name(family, cx))
                    .args(row.into())
                    .icon(family_icon_role(family))
                    .checked(active == family)
                    .enabled(true)
                    .help(self.tip_of(family, active, cx))
                    .closes_menu()
                    .into()
            })
            .collect();
        let (tools, folded) = (self.tools.clone(), folded.to_vec());
        ContextMenuSpec::new(at, rows).on_activate(move |_, row, _, cx| {
            let family = row.as_u64().and_then(|row| folded.get(row as usize));
            if let Some(&family) = family {
                tools.update(cx, |tools, cx| tools.toggle_family(family, cx));
            }
            true
        })
    }

    fn tip_of(&self, family: Family, active: Family, cx: &App) -> String {
        let name = family_name(family, cx);
        let key = bound_keys(family_info(family).hotkey, cx);
        let tip = if key.is_empty() {
            name.to_string()
        } else {
            format!("{name} ({key})")
        };
        let hint = self.hint.borrow();
        if family == active && !hint.is_empty() {
            format!("{tip}\n{hint}")
        } else {
            tip
        }
    }
}

/// Makes a button of the rail a Tab stop that a click leaves unfocused.
fn rail_stop(
    id: ElementId,
    button: Stateful<Div>,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
    stops: &mut Vec<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    stops.push(control_focus(&id, None, true, window, cx));
    let button = button
        .relative()
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            window.prevent_default();
        });
    let (button, ring) = pressable(&id, button, on_press, window, cx);
    button.when(ring, |button| {
        button.child(focus_outline(
            ThemeMetrics::RADIUS,
            0.0,
            &ControlColours::active(cx),
        ))
    })
}

impl Render for VisualToolRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(&self.tools, cx));
        }
        let p = Palette::of(cx);
        let tools = self.tools.read(cx);
        let (active, enabled) = (tools.active_family(), tools.rail_enabled(cx));

        let measured = f32::from(self.area.get().size.height);
        let height = if measured > 0.0 { measured } else { f32::MAX };
        let layout = VisualToolRailLayout::compute(height, active);

        let mut stops = Vec::new();
        let mut column = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(VisualToolRailLayout::SPACING));
        for family in rail_order() {
            if !layout.visible_families.contains(family) {
                continue;
            }
            let family = *family;
            let name = family_name(family, cx);
            let button = tool_button(
                ("visual-tool", family as usize),
                family_icon_role(family),
                VisualToolRailLayout::BUTTON_SIZE,
                active == family,
                enabled,
                window,
                cx,
            )
            .a11y_checkbox(name, active == family)
            .tooltip(tip_builder(self.tip_of(family, active, cx)));
            let button = if enabled {
                let tools = self.tools.clone();
                let choose = move |_: &mut Window, cx: &mut App| {
                    tools.update(cx, |tools, cx| {
                        tools.toggle_family(family, cx);
                    });
                };
                let id = ("visual-tool", family as usize).into();
                rail_stop(id, button, choose, &mut stops, window, cx)
            } else {
                button
            };
            column = column.child(button);
        }
        if layout.more_visible {
            let more_text = translate(cx, "visual-tools-more-tools");
            let more_cell = self.more.clone();
            let mut more = tool_button(
                "visual-tools-more",
                "menu-more",
                VisualToolRailLayout::BUTTON_SIZE,
                false,
                enabled,
                window,
                cx,
            )
            .relative()
            .a11y_button(more_text.clone())
            .child(bounds_probe(self.more.clone(), None));
            if !self.more_menu.is_open() {
                more = more.tooltip(tip_builder(more_text));
            }
            if enabled {
                let folded = layout.folded_families.clone();
                more = more.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| this.more_menu.press()),
                );
                let view = cx.weak_entity();
                let open = move |window: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |this, cx| {
                        let spec = this.folded_tools(beside(more_cell.get()), &folded, cx);
                        click_menu_button(this, |rail| &mut rail.more_menu, spec, window, cx);
                    });
                };
                let id = "visual-tools-more".into();
                more = rail_stop(id, more, open, &mut stops, window, cx);
            }
            column = column.child(more);
        }

        let entity = cx.entity_id();
        div()
            .id("visual-tool-rail")
            .relative()
            .flex_shrink_0()
            .w(px(VisualToolRailLayout::RAIL_WIDTH))
            .h_full()
            .overflow_hidden()
            .border_1()
            .border_color(p.line)
            .pt(px(VisualToolRailLayout::PADDING - 1.0))
            .child(bounds_probe(self.area.clone(), Some(entity)))
            .child(column.on_key_down(move |event, window, cx| {
                let focused = stops.iter().position(|stop| stop.is_focused(window));
                let Some(at) = focused.filter(|_| !event.keystroke.modifiers.modified()) else {
                    return;
                };
                let step = match event.keystroke.key.as_str() {
                    "up" => stops.len() - 1,
                    "down" => 1,
                    _ => return,
                };
                focus_as_tab(&stops[(at + step) % stops.len()], window, cx);
                cx.stop_propagation();
            }))
    }
}
