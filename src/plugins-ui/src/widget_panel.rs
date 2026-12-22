use std::borrow::Cow;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    Render, SharedString, Window, div, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelState,
};
use hikari_plugin_protocol::{DEFAULT_PANEL_ICON, PanelArea};
use hikari_shell::{
    I18nEntity, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use serde_json::Value;

use crate::runtime::{DeclarativePanelState, PluginRuntimeGlobal};

fn panel_placement(area: PanelArea) -> DockPlacement {
    match area {
        PanelArea::Left => DockPlacement::Left,
        PanelArea::Right => DockPlacement::Right,
        PanelArea::Bottom => DockPlacement::Bottom,
        PanelArea::Top | PanelArea::Center | PanelArea::Floating => DockPlacement::Right,
    }
}

/// Dockable GPUI view rendering one plugin's declarative widget tree with its own panel icon (#1666).
pub struct PluginWidgetPanelView {
    spec: DeclarativePanelState,
    focus_handle: FocusHandle,
}

impl EventEmitter<PanelEvent> for PluginWidgetPanelView {}

impl PluginWidgetPanelView {
    pub fn new(spec: DeclarativePanelState, cx: &mut Context<Self>) -> Self {
        Self {
            spec,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn spec(&self) -> &DeclarativePanelState {
        &self.spec
    }

    fn render_widget_node(node: &Value, depth: usize, cx: &App) -> AnyElement {
        if depth > 24 {
            return div().into_any_element();
        }
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let text_col = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let control = colour_to_rgba(roles.control());
        let line = colour_to_rgba(roles.line());

        match node.get("kind").and_then(Value::as_str).unwrap_or("") {
            "column" => {
                let mut col = div().flex().flex_col().gap(px(ThemeMetrics::SPACING[1]));
                for child in node
                    .get("children")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    col = col.child(Self::render_widget_node(child, depth + 1, cx));
                }
                col.into_any_element()
            }
            "row" => {
                let mut row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(ThemeMetrics::SPACING[1]));
                for child in node
                    .get("children")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    row = row.child(Self::render_widget_node(child, depth + 1, cx));
                }
                row.into_any_element()
            }
            "label" => {
                let text = node
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let style = node.get("style").and_then(Value::as_str).unwrap_or("body");
                let mut el = div().text_color(if style == "muted" { muted } else { text_col });
                if style == "heading" {
                    el = el.font_weight(gpui::FontWeight::SEMIBOLD);
                } else if style == "small" {
                    el = el.text_xs();
                }
                el.child(text).into_any_element()
            }
            "button" => {
                let label = node
                    .get("label")
                    .or_else(|| node.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(text_col)
                    .text_xs()
                    .child(label)
                    .into_any_element()
            }
            "separator" => div().h(px(1.0)).w_full().bg(line).into_any_element(),
            _ => div().into_any_element(),
        }
    }
}

impl Focusable for PluginWidgetPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PluginWidgetPanelView {
    fn panel_name(&self) -> &'static str {
        "plugin-widget"
    }

    fn dump(&self, _cx: &App) -> PanelState {
        PanelState::new(self.spec.dock_id.clone())
    }
}

impl Panel for PluginWidgetPanelView {
    fn title(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let icon = IconBridge::try_global(cx).and_then(|b| {
            b.icon_element(
                &self.spec.icon_role,
                px(16.0),
                roles.text(),
                roles.accent(),
                false,
                window,
            )
            .or_else(|| {
                b.icon_element(
                    DEFAULT_PANEL_ICON,
                    px(16.0),
                    roles.text(),
                    roles.accent(),
                    false,
                    window,
                )
            })
        });
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(icon)
            .child(SharedString::from(self.spec.title.clone()))
    }
}

impl Render for PluginWidgetPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let bg = colour_to_rgba(theme.roles.panel());
        let text = colour_to_rgba(theme.roles.text());
        let live_tree = cx
            .try_global::<PluginRuntimeGlobal>()
            .and_then(|rt| {
                rt.with_state(|st| {
                    st.widget_panels
                        .get(&self.spec.dock_id)
                        .and_then(|p| p.tree.clone())
                })
            })
            .or_else(|| self.spec.tree.clone());

        let mut root = div()
            .id(SharedString::from(self.spec.dock_id.clone()))
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(bg)
            .text_color(text)
            .p(panel_padding_px())
            .track_focus(&self.focus_handle);
        if let Some(tree) = live_tree {
            root = root.child(Self::render_widget_node(&tree, 0, cx));
        }
        root
    }
}

/// Lazy `PanelRegistration` for a plugin's declarative widget panel carrying its resolved icon (#1666).
pub struct PluginWidgetPanelRegistration {
    spec: DeclarativePanelState,
}

impl PluginWidgetPanelRegistration {
    pub fn new(spec: DeclarativePanelState) -> Self {
        Self { spec }
    }
}

impl PanelRegistration for PluginWidgetPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let (min_w, min_h) = self.spec.minimum_size;
        PanelDescriptor {
            icon: Some(Cow::Owned(self.spec.icon_role.clone())),
            preferred_placement: panel_placement(self.spec.area),
            minimum_body_hint: size(px(min_w as f32), px(min_h as f32)),
            allowed_in_sidebar: true,
            show_in_view_menu: true,
            ..PanelDescriptor::new(
                Cow::Owned(self.spec.dock_id.clone()),
                Cow::Borrowed("plugins-panel"),
            )
        }
    }

    fn build_entry(
        &self,
        _i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let (min_w, min_h) = self.spec.minimum_size;
        let meta = DockPanelMeta {
            name: self.spec.dock_id.clone(),
            title: SharedString::from(self.spec.title.clone()),
            icon: Some(SharedString::from(self.spec.icon_role.clone())),
            min_size: size(px(min_w as f32), px(min_h as f32)),
            closable: true,
            floatable: true,
            allowed_in_sidebar: true,
            preferred_placement: panel_placement(self.spec.area),
        };
        let spec = self.spec.clone();
        let entity = cx.new(|cx| PluginWidgetPanelView::new(spec, cx));
        DockPanelEntry::new(meta, entity)
    }
}
