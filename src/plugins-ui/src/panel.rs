use std::borrow::Cow;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    MouseButton, MouseDownEvent, Render, SharedString, Window, div, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelState,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_plugin_protocol::{DEFAULT_PANEL_ICON, PanelArea};
use hikari_shell::{
    CommandRegistry, EmptyStateView, I18nEntity, PanelDescriptor, PanelRegistration, active_theme,
    colour_to_rgba, panel_padding_px,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use serde_json::Value;

use crate::controller::{
    PluginDetailsViewModel, PluginsPanelController, PluginsTab, SelectedPluginTarget,
};
use crate::runtime::{DeclarativePanelState, PluginRuntimeGlobal};
use crate::wiring::{PluginsPanelRequest, PluginsUnsandboxed};

pub const PANEL_PLUGINS: &str = "Plugins";
pub const CMD_OPEN_PLUGIN_SETTINGS: &str = "PLUGINS_OPEN_SETTINGS";

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

fn with_i18n<R>(i18n: &Option<Entity<I18nEntity>>, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match i18n {
        Some(entity) => f(entity.read(cx).runtime()),
        None => BUNDLED_I18N.with(f),
    }
}

fn tr(i18n: &Option<Entity<I18nEntity>>, cx: &App, key: &str) -> SharedString {
    with_i18n(i18n, cx, |r| SharedString::from(r.get(key).into_owned()))
}

fn tr_fmt(
    i18n: &Option<Entity<I18nEntity>>,
    cx: &App,
    key: &str,
    args: &FluentArgs<'_>,
) -> SharedString {
    with_i18n(i18n, cx, |r| SharedString::from(r.format(key, args)))
}

fn panel_placement(area: PanelArea) -> DockPlacement {
    match area {
        PanelArea::Left => DockPlacement::Left,
        PanelArea::Right => DockPlacement::Right,
        PanelArea::Bottom => DockPlacement::Bottom,
        PanelArea::Top | PanelArea::Center | PanelArea::Floating => DockPlacement::Right,
    }
}

/// Dockable right-side-bar Plugins extensions view (#1657).
pub struct PluginsPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: PluginsPanelController,
    focus_handle: FocusHandle,
}

impl EventEmitter<PanelEvent> for PluginsPanelView {}

impl PluginsPanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "plugins-plugins");
        let cached_i18n_gen = i18n.as_ref().map_or(0, |e| e.read(cx).generation());
        Self {
            title,
            cached_i18n_gen,
            i18n,
            controller: PluginsPanelController::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &PluginsPanelController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut PluginsPanelController {
        &mut self.controller
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title = SharedString::from(r.get("plugins-plugins").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }

    fn render_details(
        &self,
        details: &PluginDetailsViewModel,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let control = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let danger = colour_to_rgba(roles.danger());

        let icon_el = IconBridge::try_global(cx).and_then(|b| {
            b.icon_element(
                &details.icon_role,
                px(24.0),
                roles.text(),
                roles.accent(),
                false,
                window,
            )
            .or_else(|| {
                b.icon_element(
                    DEFAULT_PANEL_ICON,
                    px(24.0),
                    roles.text(),
                    roles.accent(),
                    false,
                    window,
                )
            })
        });

        let mut pane = div()
            .id("plugins-details-pane")
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .p(px(ThemeMetrics::SPACING[2]))
            .border_t_1()
            .border_color(line)
            .text_color(text)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .children(icon_el)
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(details.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(details.version.clone()),
                    ),
            );

        if let Some(since) = &details.built_in_since {
            let mut args = FluentArgs::new();
            args.set("version", since.as_str());
            pane = pane.child(div().text_xs().text_color(muted).child(tr_fmt(
                &self.i18n,
                cx,
                "plugins-built-in-since",
                &args,
            )));
            return pane.into_any_element();
        }

        if !details.summary.is_empty() {
            pane = pane.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(details.summary.clone()),
            );
        }

        for reason in details.revoked_reason.iter().chain(&details.last_error) {
            pane = pane.child(div().text_xs().text_color(danger).child(reason.clone()));
        }

        let unsandboxed = cx
            .try_global::<PluginsUnsandboxed>()
            .is_some_and(|unsandboxed| unsandboxed.0);
        if unsandboxed && details.runs_code {
            let warning = colour_to_rgba(roles.warning());
            let note = tr(&self.i18n, cx, "plugins-hikarisub-keeps-it-to-these");
            pane = pane.child(div().text_xs().text_color(warning).child(note));
        }

        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]));
        let plugin_id = details.id.clone();
        let next_enabled = !details.enabled;
        let toggle_label = tr(
            &self.i18n,
            cx,
            if details.enabled {
                "plugins-off"
            } else {
                "plugins-on"
            },
        );
        actions = actions.child(
            div()
                .id("plugins-detail-toggle")
                .px_2()
                .py_1()
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(if details.enabled { control } else { accent })
                .text_color(if details.enabled { text } else { on_accent })
                .text_xs()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_this, _: &MouseDownEvent, _window, cx| {
                        if let Err(err) =
                            crate::wiring::set_plugin_enabled(&plugin_id, next_enabled, cx)
                        {
                            crate::wiring::report_error("plugins-plugin-not-changed", &err, cx);
                        }
                        cx.notify();
                    }),
                )
                .child(toggle_label),
        );

        if details.has_settings_link {
            let target_section = details.settings_target_section.clone();
            let settings_label = tr(&self.i18n, cx, "plugins-settings-ellipsis");
            actions = actions.child(
                div()
                    .id("plugins-detail-settings-link")
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(text)
                    .text_xs()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_this, _: &MouseDownEvent, window, cx| {
                            if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
                                rt.with_state_mut(|st, _| {
                                    st.pending_settings_open = Some(target_section.clone());
                                });
                            }
                            let _ = CommandRegistry::dispatch_global(
                                CMD_OPEN_PLUGIN_SETTINGS,
                                &serde_json::json!({ "section": target_section }),
                                Some(window),
                                cx,
                            );
                        }),
                    )
                    .child(settings_label),
            );
        }

        if details.marked_lines > 0 {
            let clear_id = details.id.clone();
            let clear_label = tr(&self.i18n, cx, "plugins-clear-marks");
            actions = actions.child(
                div()
                    .id("plugins-detail-clear-marks")
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(text)
                    .text_xs()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_this, _: &MouseDownEvent, _window, cx| {
                            if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
                                rt.with_state_mut(|st, _| {
                                    st.clear_plugin_marks(&clear_id);
                                });
                                cx.notify();
                            }
                        }),
                    )
                    .child(clear_label),
            );
        }

        pane.child(actions).into_any_element()
    }
}

impl Focusable for PluginsPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PluginsPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_PLUGINS
    }
}

impl Panel for PluginsPanelView {
    fn title(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let icon = IconBridge::try_global(cx).and_then(|b| {
            b.icon_element(
                DEFAULT_PANEL_ICON,
                px(16.0),
                roles.text(),
                roles.accent(),
                false,
                window,
            )
        });
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(icon)
            .child(self.title.clone())
    }
}

impl Render for PluginsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        if let Some(plugin) = cx
            .try_global::<PluginsPanelRequest>()
            .and_then(|r| r.0.clone())
        {
            cx.set_global(PluginsPanelRequest(None));
            self.controller.set_tab(PluginsTab::Installed);
            self.controller
                .select(Some(SelectedPluginTarget::Installed(plugin)));
        }
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let select = colour_to_rgba(roles.select());
        let control = colour_to_rgba(roles.control());
        let pad = panel_padding_px();

        let installed_tab_label = tr(&self.i18n, cx, "plugins-installed-4005b21d");
        let marketplace_tab_label = tr(&self.i18n, cx, "plugins-marketplace");

        let tab_bar = div()
            .id("plugins-panel-tabs")
            .flex()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .pb(px(ThemeMetrics::SPACING[1]))
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .id("plugins-tab-installed")
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(if self.controller.tab == PluginsTab::Installed {
                        select
                    } else {
                        control
                    })
                    .text_xs()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.controller.set_tab(PluginsTab::Installed);
                            cx.notify();
                        }),
                    )
                    .child(installed_tab_label),
            )
            .child(
                div()
                    .id("plugins-tab-marketplace")
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(if self.controller.tab == PluginsTab::Marketplace {
                        select
                    } else {
                        control
                    })
                    .text_xs()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.controller.set_tab(PluginsTab::Marketplace);
                            cx.notify();
                        }),
                    )
                    .child(marketplace_tab_label),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("pluginInstallDev")
                    .px_2()
                    .py_1()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .text_xs()
                    .cursor_pointer()
                    .hover(move |s| s.bg(control))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _: &MouseDownEvent, window, cx| {
                            let _ = CommandRegistry::dispatch_global(
                                crate::wiring::COMMAND_INSTALL_DEV,
                                &Value::Null,
                                Some(window),
                                cx,
                            );
                        }),
                    )
                    .child(tr(&self.i18n, cx, "plugins-install-dev-plugin")),
            );

        let runtime = cx.try_global::<PluginRuntimeGlobal>().cloned();
        let mut root = div()
            .id("plugins-panel-root")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .text_color(text)
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(tab_bar);

        let Some(rt) = runtime else {
            let empty_msg = tr(&self.i18n, cx, "plugins-no-plugins-installed-install-one");
            return root
                .child(EmptyStateView::new(empty_msg))
                .into_any_element();
        };

        let (installed_rows, retired_rows, details) = rt.with_state(|st| {
            (
                self.controller.installed_rows(st),
                self.controller.retired_rows(st),
                self.controller.details(st),
            )
        });

        match self.controller.tab {
            PluginsTab::Installed => {
                if installed_rows.is_empty() && retired_rows.is_empty() {
                    let empty_msg = tr(&self.i18n, cx, "plugins-no-plugins-installed-install-one");
                    root = root.child(EmptyStateView::new(empty_msg));
                } else {
                    let mut list = div()
                        .id("plugins-installed-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(ThemeMetrics::SPACING[0]));
                    for (ix, row) in installed_rows.iter().enumerate() {
                        let selected = self.controller.selected
                            == Some(SelectedPluginTarget::Installed(row.id.clone()));
                        let target_id = row.id.clone();
                        let icon_el = IconBridge::try_global(cx).and_then(|b| {
                            b.icon_element(
                                &row.icon_role,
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
                        let mut item = div()
                            .id(("plugins-installed-row", ix))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.select(Some(SelectedPluginTarget::Installed(
                                        target_id.clone(),
                                    )));
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(ThemeMetrics::SPACING[1]))
                                    .children(icon_el)
                                    .child(row.name.clone()),
                            )
                            .child(div().text_xs().text_color(muted).child(row.version.clone()));
                        if selected {
                            item = item.bg(select);
                        }
                        list = list.child(item);
                    }
                    for (ix, retired) in retired_rows.iter().enumerate() {
                        let selected = self.controller.selected
                            == Some(SelectedPluginTarget::RetiredBuiltIn(retired.id.clone()));
                        let target_id = retired.id.clone();
                        let mut args = FluentArgs::new();
                        args.set("version", retired.built_in_since.as_str());
                        let built_in = tr_fmt(&self.i18n, cx, "plugins-built-in-since", &args);
                        let mut item = div()
                            .id(("plugins-retired-row", ix))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.select(Some(
                                        SelectedPluginTarget::RetiredBuiltIn(target_id.clone()),
                                    ));
                                    cx.notify();
                                }),
                            )
                            .child(retired.name.clone())
                            .child(div().text_xs().text_color(muted).child(built_in));
                        if selected {
                            item = item.bg(select);
                        }
                        list = list.child(item);
                    }
                    root = root.child(list);
                }
            }
            PluginsTab::Marketplace => {
                let rows = rt.with_state(|st| {
                    self.controller
                        .marketplace_rows(st, env!("CARGO_PKG_VERSION"))
                });
                if self.controller.marketplace_loading {
                    let loading = tr(&self.i18n, cx, "plugins-loading-the-marketplace");
                    root = root.child(div().text_xs().text_color(muted).child(loading));
                } else if rows.is_empty() {
                    let empty_msg = tr(&self.i18n, cx, "plugins-the-marketplace-lists-no-plugins");
                    root = root.child(EmptyStateView::new(empty_msg));
                } else {
                    let mut list = div()
                        .id("plugins-marketplace-list")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(ThemeMetrics::SPACING[0]));
                    for (ix, row) in rows.iter().enumerate() {
                        let target_id = row.id.clone();
                        let selected = self.controller.selected
                            == Some(SelectedPluginTarget::Marketplace(row.id.clone()));
                        let mut item = div()
                            .id(("plugins-market-row", ix))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .py_1()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.select(Some(
                                        SelectedPluginTarget::Marketplace(target_id.clone()),
                                    ));
                                    cx.notify();
                                }),
                            )
                            .child(row.name.clone())
                            .child(div().text_xs().text_color(muted).child(row.version.clone()));
                        if selected {
                            item = item.bg(select);
                        }
                        list = list.child(item);
                    }
                    root = root.child(list);
                }
            }
        }

        if let Some(d) = details {
            root = root.child(self.render_details(&d, window, cx));
        }

        root.into_any_element()
    }
}

/// Lazy `PanelRegistration` placing the Plugins extensions view in the right side bar (#1657).
pub struct PluginsPanelRegistration;

impl PanelRegistration for PluginsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some(Cow::Borrowed("plugins")),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(260.0), px(200.0)),
            allowed_in_sidebar: true,
            show_in_view_menu: true,
            ..PanelDescriptor::new(
                Cow::Borrowed(PANEL_PLUGINS),
                Cow::Borrowed("plugins-plugins"),
            )
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| PluginsPanelView::new(Some(i18n.clone()), cx));
        DockPanelEntry::new(meta, entity)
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
