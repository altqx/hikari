use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Pixels, Render, ScrollHandle, SharedString, WeakEntity, Window, canvas, div,
    prelude::*, px, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_plugin_protocol::DEFAULT_PANEL_ICON;
use hikari_settings::{SettingValue, ids};
use hikari_shell::controls::{
    CheckBox, LinkButton, Popover, Segment, SegmentedButtons, ToolButton,
};
use hikari_shell::{
    CommandAvailability, CommandRegistry, EmptyStateView, I18nEntity, LocaleDirectionExt as _,
    PanelDescriptor, PanelRegistration, SettingsHandle, active_theme, colour_to_rgba,
    panel_padding_px, panel_window, program_direction,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use serde_json::{Value, json};

use crate::controller::{PluginsPanelController, PluginsTab, SelectedPluginTarget};
use crate::installing::tell;
use crate::market::{MarketStatus, MarketplaceHandle, setting};
use crate::market_view::{MarketView, t, text_padding};
use crate::runtime::PluginRuntimeGlobal;
use crate::wiring::{
    COMMAND_INSTALL_DEV, COMMAND_INSTALL_FILE, COMMAND_SAVE_THEME_COPY, PluginsPanelRequest,
    set_plugin_enabled,
};

mod details;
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
    updates_open: bool,
    updates_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            updates_open: false,
            updates_anchor: Rc::default(),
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
                if self.controller.tab == PluginsTab::Installed {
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

    fn updates_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.updates_open {
            return None;
        }
        let checks = setting(ids::PLUGINS_CHECK_UPDATES, cx);
        let switch = |button: &'static str, label: &str, id: &'static str| {
            CheckBox::new(button, t(cx, label, &[]))
                .checked(setting(id, cx))
                .on_toggle(move |on, _, cx| set_setting(id, on, cx))
        };
        let note = |id: &str| {
            text_padding(div(), 22.0, 0.0, program_direction(cx))
                .max_w(px(300.0))
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                .child(t(cx, id, &[]))
        };
        let close = |this: WeakEntity<Self>| {
            move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.updates_open = false;
                    cx.notify();
                });
            }
        };
        let this = cx.entity().downgrade();
        let settings = close(this.clone());
        let title = t(cx, "plugins-plugin-updates", &[]);
        let popover = Popover::new("pluginUpdatesPopover", self.updates_anchor.get(), title)
            .show_title(true)
            .on_keep(close(this.clone()))
            .on_revert(close(this))
            .child(switch(
                "pluginCheckUpdatesSetting",
                "plugins-check-for-plugin-updates",
                ids::PLUGINS_CHECK_UPDATES,
            ))
            .child(note("plugins-at-start-and-once-a"))
            .child(
                switch(
                    "pluginAutoUpdateSetting",
                    "plugins-install-updates-automatically",
                    ids::PLUGINS_AUTO_UPDATE,
                )
                .disabled(!checks),
            )
            .child(note("plugins-only-for-marketplace-plugins-once"))
            .child(
                LinkButton::new(
                    "pluginUpdatesInSettings",
                    t(cx, "plugins-also-in-settings-updates-and", &[]),
                )
                .icon("settings")
                .on_click(move |_, window, cx| {
                    settings(window, cx);
                    open_setting("hikarisub://settings/plugins.checkUpdates", window, cx);
                }),
            );
        Some(popover.into_any_element())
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
        let line = colour_to_rgba(roles.line());
        let pad = panel_padding_px();

        let updates = cx
            .try_global::<MarketplaceHandle>()
            .map_or(0, |market| market.0.read(cx).updates());
        let installed_tab_label = if updates > 0 {
            t(cx, "plugins-installed-e9d64b25", &[&updates.to_string()])
        } else {
            tr(&self.i18n, cx, "plugins-installed-4005b21d")
        };
        let marketplace_tab_label = tr(&self.i18n, cx, "plugins-marketplace");

        let can_install = cx.try_global::<CommandRegistry>().is_some_and(|commands| {
            matches!(
                commands.availability(COMMAND_INSTALL_FILE, cx),
                CommandAvailability::Enabled
            )
        });
        let market = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
        let update_options = market.is_some().then(|| {
            let anchor = Rc::clone(&self.updates_anchor);
            div()
                .relative()
                .child(
                    ToolButton::new(
                        "pluginUpdateOptions",
                        "plugin-update",
                        t(cx, "plugins-plugin-updates", &[]),
                    )
                    .checked(self.updates_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.updates_open = !this.updates_open;
                        cx.notify();
                    })),
                )
                .child(
                    canvas(
                        move |bounds, _, _| anchor.set(Some(bounds)),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .children(self.updates_popover(cx))
        });
        let views = market.is_some().then(|| {
            SegmentedButtons::new(
                "pluginManagerView",
                vec![
                    Segment::new(installed_tab_label).icon("plugins"),
                    Segment::new(marketplace_tab_label).icon("marketplace"),
                ],
                usize::from(self.controller.tab == PluginsTab::Marketplace),
            )
            .shortens()
            .aria_label(self.title.clone())
            .on_activate(cx.processor(|this, index, window, cx| {
                if index == 0 {
                    this.controller.set_tab(PluginsTab::Installed);
                    if let Some(list) = &this.installed {
                        window.focus(&list.focus, cx);
                    }
                } else if let Some(market) = this.market_view(window, cx) {
                    this.controller.set_tab(PluginsTab::Marketplace);
                    market.update(cx, |market, cx| market.open(window, cx));
                }
                cx.notify();
            }))
        });
        let tab_bar = div()
            .id("plugins-panel-tabs")
            .flex()
            .flex_row_for(program_direction(cx))
            .flex_wrap()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .pb(px(ThemeMetrics::SPACING[1]))
            .border_b_1()
            .border_color(line)
            .children(views)
            .child(div().flex_1())
            .child(
                ToolButton::new(
                    "pluginInstallFromFile",
                    "plugin-install",
                    tr(&self.i18n, cx, "plugins-install-from-file"),
                )
                .disabled(!can_install)
                .on_click(|_, window, cx| run_command(COMMAND_INSTALL_FILE, window, cx)),
            )
            .child(
                ToolButton::new(
                    "pluginInstallDev",
                    "folder-open",
                    tr(&self.i18n, cx, "plugins-install-dev-plugin"),
                )
                .disabled(!can_install)
                .on_click(|_, window, cx| run_command(COMMAND_INSTALL_DEV, window, cx)),
            )
            .child(
                ToolButton::new(
                    "pluginSaveThemeCopy",
                    "theme",
                    tr(&self.i18n, cx, "plugins-save-a-copy-as-a"),
                )
                .disabled(!can_install)
                .on_click(|_, window, cx| run_command(COMMAND_SAVE_THEME_COPY, window, cx)),
            )
            .children(market.map(|market| {
                let loading = *market.read(cx).status() == MarketStatus::Loading;
                ToolButton::new(
                    "pluginCheckUpdates",
                    "check-updates",
                    tr(&self.i18n, cx, "plugins-check-for-updates"),
                )
                .disabled(loading)
                .on_click(move |_, _, cx| market.update(cx, |market, cx| market.refresh(cx)))
            }))
            .children(update_options);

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
            .child(tab_bar);

        let Some(rt) = runtime else {
            let empty_msg = tr(&self.i18n, cx, "plugins-no-plugins-installed-install-one");
            return root
                .child(EmptyStateView::new(empty_msg))
                .into_any_element();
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
        let (needs, shown, nothing_installed, chosen) = with_i18n(&self.i18n, cx, |i18n| {
            rt.with_state(|st| {
                self.controller.choose_a_plugin(st);
                let locked = st.window_project(shell).filter(|p| p.is_locked());
                let needs = ProjectNeeds {
                    is_locked: locked.is_some(),
                    missing: st.missing_in(shell),
                };
                (
                    needs,
                    Rc::new(list.shown(st, locked, i18n, cx)),
                    st.listed_plugins().is_empty() && st.retired_built_ins.is_empty(),
                    self.controller.chosen(st),
                )
            })
        });
        root = root
            .child(list.filter_field(cx))
            .children(project_rows(&needs, window, cx))
            .child(list.list(shown, nothing_installed, cx));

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
