use std::borrow::Cow;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    Render, ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelState,
};
use hikari_plugin_protocol::{DEFAULT_PANEL_ICON, PanelArea};
use hikari_shell::controls::{
    BODY_TEXT, Button, ControlColours, LinkButton, ScrollBar, icon_element, rgba,
};
use hikari_shell::{
    I18nEntity, LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme,
    panel_padding_px, program_direction,
};
use hikari_theme::IconBridge;

use crate::panels::{PanelStatus, ShownMark, drop_files, panel_status, send_panel_event};
use crate::processes::{PanelDrawn, PluginsChanged, plugins_watch, start_plugin};
use crate::runtime::{DeclarativePanelState, PluginRuntimeGlobal};
use crate::surface::PluginSurface;
use crate::surface::values::flag;
use crate::wiring::{open_plugins_panel, report_error, set_plugin_enabled, tr};

const PLACEHOLDER_WIDTH: f32 = 360.0;
const PLACEHOLDER_ICON: f32 = 32.0;

fn panel_placement(area: PanelArea) -> DockPlacement {
    match area {
        PanelArea::Left => DockPlacement::Left,
        PanelArea::Right => DockPlacement::Right,
        PanelArea::Bottom => DockPlacement::Bottom,
        PanelArea::Top | PanelArea::Center | PanelArea::Floating => DockPlacement::Right,
    }
}

const DROP_GROUP: &str = "plugin-panel-drop";

/// A dock panel that draws the widget tree its plugin renders, or says why there is none.
pub struct PluginWidgetPanelView {
    spec: DeclarativePanelState,
    plugin_name: String,
    status: PanelStatus,
    surface: Entity<PluginSurface>,
    takes_files: bool,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    _watches: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for PluginWidgetPanelView {}

impl PluginWidgetPanelView {
    pub fn new(spec: DeclarativePanelState, cx: &mut Context<Self>) -> Self {
        let dock = spec.dock_id.clone();
        let send = Rc::new(move |event, cx: &mut App| send_panel_event(&dock, event, cx));
        let root = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
            rt.with_state(|st| {
                let plugin = st.plugins.get(&spec.plugin_id)?;
                Some(plugin.package_root.clone())
            })
        });
        let surface = cx.new(|_| PluginSurface::new(root.unwrap_or_default(), send));
        let mut watches = Vec::new();
        if let Some(watch) = plugins_watch(cx) {
            watches.push(cx.subscribe(&watch, |this, _, _: &PluginsChanged, cx| this.refresh(cx)));
            watches.push(cx.subscribe(&watch, |this, _, drawn: &PanelDrawn, cx| {
                if drawn.dock == this.spec.dock_id {
                    this.refresh(cx);
                }
            }));
        }
        let mut this = Self {
            plugin_name: String::new(),
            status: PanelStatus::Missing,
            surface,
            takes_files: false,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _watches: watches,
            spec,
        };
        this.refresh(cx);
        this
    }

    pub fn spec(&self) -> &DeclarativePanelState {
        &self.spec
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.status = panel_status(&self.spec.plugin_id, &self.spec.panel_id, cx);
        let live = cx.try_global::<PluginRuntimeGlobal>().map(|rt| {
            rt.with_state(|st| {
                let plugin = st.plugins.get(&self.spec.plugin_id);
                let panel = st.widget_panels.get(&self.spec.dock_id);
                (
                    plugin.map(|p| (p.name.clone(), p.package_root.clone())),
                    panel.cloned(),
                )
            })
        });
        let (plugin, panel) = live.unwrap_or_default();
        if let Some(panel) = panel {
            self.spec = panel;
        } else {
            self.spec.tree = None;
        }
        let tree = self.spec.tree.clone();
        self.takes_files = tree.as_deref().is_some_and(|tree| flag(tree, "drop"));
        self.surface.update(cx, |surface, cx| {
            if let Some((name, root)) = plugin {
                self.plugin_name = name;
                surface.set_package_root(root);
            }
            surface.set_tree(tree, cx);
        });
        cx.notify();
    }

    fn placeholder(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let plugin = self.spec.plugin_id.clone();
        let named = |id: &str| {
            let name = if self.plugin_name.is_empty() {
                tr(cx, "plugins-its-plugin", &[])
            } else {
                self.plugin_name.clone()
            };
            tr(cx, id, &[("arg1", name)])
        };
        let (says, detail, action, action_icon, troubled) = match &self.status {
            PanelStatus::Missing => (
                named("plugins-isn-t-installed"),
                tr(
                    cx,
                    "plugins-the-layout-keeps-this-place",
                    &[("arg1", self.spec.title.clone())],
                ),
                "plugins-open-plugins",
                "plugins",
                false,
            ),
            PanelStatus::Off => (
                named("plugins-is-turned-off"),
                String::new(),
                "plugins-turn-on",
                "plugin-turn-on",
                false,
            ),
            PanelStatus::Failed(reason) => (
                named("plugins-didn-t-start-6ba6a093"),
                reason.clone(),
                "plugins-start-again",
                "restart",
                true,
            ),
            PanelStatus::Stopped(reason) => (
                named("plugins-stopped-a051c57e"),
                reason.clone(),
                "plugins-start-again",
                "restart",
                true,
            ),
            PanelStatus::Running => Default::default(),
        };
        let (icon, tint) = if troubled {
            ("notice-warning", c.warning)
        } else {
            ("plugins", c.muted)
        };
        let status = self.status.clone();
        let (act_on, details_of) = (plugin.clone(), plugin);
        let action = Button::new("pluginPanelAction", tr(cx, action, &[]))
            .icon(action_icon)
            .on_click(move |_, _, cx| match &status {
                PanelStatus::Missing => open_plugins_panel(Some(&act_on), cx),
                PanelStatus::Off => {
                    if let Err(reason) = set_plugin_enabled(&act_on, true, cx) {
                        report_error("plugins-the-plugin-didn-t-start", &reason, cx);
                    }
                }
                _ => start_plugin(&act_on, cx),
            });
        let details = troubled.then(|| {
            let link = LinkButton::new("pluginPanelDetails", tr(cx, "plugins-details", &[]));
            link.on_click(move |_, _, cx| open_plugins_panel(Some(&details_of), cx))
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(12.0))
            .child(
                div()
                    .w_full()
                    .max_w(px(PLACEHOLDER_WIDTH))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .text_center()
                    .children(icon_element(
                        icon,
                        PLACEHOLDER_ICON,
                        tint,
                        false,
                        window,
                        cx,
                    ))
                    .child(div().w_full().child(says))
                    .when(!detail.is_empty(), |column| {
                        column.child(div().w_full().text_color(rgba(c.muted)).child(detail))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row_for(program_direction(cx))
                            .items_center()
                            .gap(px(12.0))
                            .child(action)
                            .children(details),
                    ),
            )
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
        let icon = IconBridge::try_global(cx).and_then(|bridge| {
            [self.spec.icon_role.as_str(), DEFAULT_PANEL_ICON]
                .into_iter()
                .find_map(|role| {
                    bridge.icon_element(role, px(16.0), roles.text(), roles.accent(), false, window)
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dock = self.spec.dock_id.clone();
        window.use_keyed_state("shown", cx, |_, cx| ShownMark::new(&dock, cx));
        let mut root = div()
            .id(SharedString::from(self.spec.dock_id.clone()))
            .relative()
            .size_full()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .text_size(px(BODY_TEXT))
            .track_focus(&self.focus_handle);
        if self.status != PanelStatus::Running {
            return root.child(self.placeholder(window, cx));
        }
        if self.takes_files {
            let plugin = self.spec.plugin_id.clone();
            root = root
                .group(DROP_GROUP)
                .on_drop(move |paths: &ExternalPaths, _, cx| {
                    drop_files(&dock, &plugin, paths.paths(), cx);
                });
        }
        root.child(
            div()
                .id("scroll")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p(panel_padding_px())
                .child(self.surface.clone()),
        )
        .child(ScrollBar::vertical("bar", &self.scroll))
        .when(self.takes_files, |root| {
            root.child(
                div()
                    .absolute()
                    .inset_0()
                    .group_drag_over::<ExternalPaths>(DROP_GROUP, move |style| {
                        style.border_2().border_color(rgba(c.accent))
                    }),
            )
        })
    }
}

/// Builds a plugin's widget panel when the dock first needs it.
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
