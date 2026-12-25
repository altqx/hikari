use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, Pixels,
    Render, ScrollHandle, SharedString, Window, div, prelude::*, px, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_plugin_protocol::DEFAULT_PANEL_ICON;
use hikari_settings::SettingValue;
use hikari_shell::{
    CommandRegistry, I18nEntity, LocaleDirectionExt as _, PanelDescriptor, PanelRegistration,
    SettingsHandle, active_theme, colour_to_rgba, panel_padding_px, panel_window,
    program_direction,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use serde_json::{Value, json};

use crate::controller::{PluginsPanelController, PluginsTab, SelectedPluginTarget};
use crate::installing::tell;
use crate::market::MarketplaceHandle;
use crate::market_view::MarketView;
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal};
use crate::sync_approval::sync_approval_section;
use crate::wiring::{PluginsPanelRequest, set_plugin_enabled};

mod details;
mod header;
mod installed_list;
mod program_rows;
mod project_rows;

use installed_list::InstalledList;
use project_rows::{ProjectNeeds, project_rows};

pub const PANEL_PLUGINS: &str = "Plugins";

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

fn open_setting(link: &str, window: &mut Window, cx: &mut App) {
    let link = json!({ "link": link });
    let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, Some(window), cx);
}

fn run_command(command: &str, window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx);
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

fn set_enabled(plugin: &str, enabled: bool, cx: &mut App) {
    if let Err(err) = set_plugin_enabled(plugin, enabled, cx) {
        tell("plugins-plugin-not-changed", err, cx);
    }
    cx.refresh_windows();
}

fn set_setting(id: &str, on: bool, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        let _ = settings.update(cx, |settings, cx| {
            settings.set(id, SettingValue::Bool(on), cx)
        });
    }
}

/// Dockable right-side-bar Plugins extensions view (#1657).
pub struct PluginsPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: PluginsPanelController,
    market: Option<Entity<MarketView>>,
    installed: Option<InstalledList>,
    details: ScrollHandle,
    not_now: BTreeSet<String>,
    menu_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            market: None,
            installed: None,
            details: ScrollHandle::new(),
            not_now: BTreeSet::new(),
            menu_anchor: Rc::default(),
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

    /// The Marketplace view, once the app offers a marketplace.
    fn market_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<MarketView>> {
        if self.market.is_none() {
            let market = cx.try_global::<MarketplaceHandle>()?.0.clone();
            self.market = Some(cx.new(|cx| MarketView::new(market, window, cx)));
        }
        self.market.clone()
    }

    fn take_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<PluginsPanelRequest>() {
            return;
        }
        match std::mem::take(cx.global_mut::<PluginsPanelRequest>()) {
            PluginsPanelRequest::None => {}
            PluginsPanelRequest::Installed(plugin) => {
                self.controller.set_tab(PluginsTab::Installed);
                self.controller
                    .select(Some(SelectedPluginTarget::Installed(plugin)));
                if let Some(list) = &self.installed {
                    list.clear_filter(window, cx);
                }
            }
            PluginsPanelRequest::Choose(plugin) => {
                if self.controller.tab != PluginsTab::Marketplace {
                    self.controller
                        .select(Some(SelectedPluginTarget::Installed(plugin)));
                }
            }
            PluginsPanelRequest::Market {
                search,
                category,
                listing,
            } => {
                if let Some(market) = self.market_view(window, cx) {
                    self.controller.set_tab(PluginsTab::Marketplace);
                    market.update(cx, |market, cx| {
                        market.show(search, category, listing, window, cx);
                    });
                }
            }
        }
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
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap_1()
            .children(icon)
            .child(self.title.clone())
    }
}

impl Render for PluginsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.take_request(window, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let pad = panel_padding_px();

        let runtime = cx.try_global::<PluginRuntimeGlobal>().cloned();
        let mut root = div()
            .id("plugins-panel-root")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .text_color(text)
            .text_align_for(program_direction(cx))
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(self.title_row(cx));

        let turned_off = runtime.as_ref().map_or(0, |rt| {
            rt.with_state(|st| {
                let plugins = st.listed_plugins();
                plugins.values().filter(|plugin| !plugin.enabled).count()
            })
        });
        root = root.child(self.view_row(turned_off, cx));

        let Some(rt) = runtime else {
            return root.child(self.nothing_installed(cx)).into_any_element();
        };

        if self.controller.tab == PluginsTab::Marketplace {
            return root
                .children(self.market_view(window, cx))
                .into_any_element();
        }

        let list = self
            .installed
            .get_or_insert_with(|| InstalledList::new(window, cx));
        let shell = panel_window(window, cx);
        let view = self.controller.tab;
        let market = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
        let in_view = |plugin: &ManagedPluginSnapshot| match view {
            PluginsTab::Updates => market
                .as_ref()
                .is_some_and(|market| market.read(cx).has_waiting_update(&plugin.id)),
            PluginsTab::Disabled => !plugin.enabled,
            PluginsTab::Installed | PluginsTab::Marketplace => true,
        };
        let (needs, shown, is_empty, chosen) = with_i18n(&self.i18n, cx, |i18n| {
            rt.with_state(|st| {
                self.controller.choose_a_plugin(st, in_view);
                let locked = st.window_project(shell).filter(|p| p.is_locked());
                let needs = ProjectNeeds {
                    is_locked: locked.is_some(),
                    missing: st.missing_in(shell),
                };
                (
                    needs,
                    Rc::new(list.shown(st, view, in_view, locked, i18n, cx)),
                    !st.listed_plugins().into_values().any(in_view)
                        && (view != PluginsTab::Installed || st.retired_built_ins.is_empty()),
                    self.controller.chosen(st),
                )
            })
        });
        root = root
            .child(list.filter_field(cx))
            .children(project_rows(&needs, window, cx))
            .children(
                (view == PluginsTab::Installed)
                    .then(|| sync_approval_section(window, cx))
                    .flatten(),
            );
        let empty = is_empty.then(|| self.empty_view(cx));
        if let Some(list) = &self.installed {
            root = root.child(list.list(shown, empty, cx));
        }

        if let Some(chosen) = chosen {
            root = root.child(self.details(&chosen, window, cx));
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
