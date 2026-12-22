use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Bounds, Context, IntoElement, Pixels, Point, Render, SharedString, Subscription, Window,
    div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::{HotkeyWindow, I18nHandle, KeymapHandle, LocaleChanged};
use hikari_visual_tools::{Family, family_info, rail_order};

use crate::controller::{VisualToolsHandle, toggle_family};
use crate::views::{VisualToolRailLayout, family_tooltip_ftl, translate};
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, beside, bounds_probe, popup_menu, tip_builder, tool_button,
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

pub(crate) fn observe_visual_sources<V: 'static>(cx: &mut Context<V>) -> Vec<Subscription> {
    let mut subs = Vec::new();
    if let Some(ctrl) = cx.try_global::<VisualToolsHandle>().map(|h| h.0.clone()) {
        subs.push(cx.observe(&ctrl, |_, _, cx| cx.notify()));
    }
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
    subs: Option<Vec<Subscription>>,
    area: BoundsCell,
    more: BoundsCell,
    menu_at: Option<Point<Pixels>>,
    hint: SharedHint,
}

impl Default for VisualToolRail {
    fn default() -> Self {
        Self::with_hint(SharedHint::default())
    }
}

impl VisualToolRail {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_hint(hint: SharedHint) -> Self {
        Self {
            subs: None,
            area: Rc::new(Cell::new(Bounds::default())),
            more: Rc::new(Cell::new(Bounds::default())),
            menu_at: None,
            hint,
        }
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

impl Render for VisualToolRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(cx));
        }
        let p = Palette::of(cx);
        let (active, enabled) = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| {
                let ctrl = h.0.read(cx);
                (ctrl.active_family(), ctrl.rail_enabled(cx))
            })
            .unwrap_or((Family::Crosshair, false));

        let measured = f32::from(self.area.get().size.height);
        let height = if measured > 0.0 { measured } else { f32::MAX };
        let layout = VisualToolRailLayout::compute(height, active);
        if !layout.more_visible {
            self.menu_at = None;
        }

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
                button.on_click(move |_, _window, cx| {
                    toggle_family(family, cx);
                })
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
            if self.menu_at.is_none() {
                more = more.tooltip(tip_builder(more_text));
            }
            if enabled {
                more = more.on_click(cx.listener(move |this, _, _window, cx| {
                    this.menu_at = if this.menu_at.is_some() {
                        None
                    } else {
                        Some(beside(more_cell.get()))
                    };
                    cx.notify();
                }));
            }
            column = column.child(more);
        }

        let entity = cx.entity_id();
        let mut rail = div()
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
            .child(column);

        if let Some(at) = self.menu_at {
            let folded = layout.folded_families.clone();
            let entries = folded
                .iter()
                .map(|&family| {
                    let mut entry = MenuEntry::new(family_name(family, cx));
                    entry.icon = Some(family_icon_role(family).into());
                    entry.checked = Some(active == family);
                    entry.enabled = enabled;
                    entry.help = Some(self.tip_of(family, active, cx).into());
                    entry
                })
                .collect();
            let this = cx.entity().downgrade();
            let close_this = this.clone();
            rail = rail.child(popup_menu(
                "visual-tools-more-menu",
                at,
                entries,
                Rc::new(move |ix, _window, cx| {
                    if let Some(&family) = folded.get(ix) {
                        toggle_family(family, cx);
                    }
                    let _ = this.update(cx, |_, cx| cx.notify());
                }),
                None,
                Rc::new(move |_window, cx| {
                    let _ = close_this.update(cx, |rail, cx| {
                        rail.menu_at = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }
        rail
    }
}
