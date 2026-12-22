use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, MouseButton, MouseDownEvent, Pixels, Render, SharedString, WeakEntity, Window,
    canvas, div, prelude::*, px, relative, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::{FluentArgs, I18n};
use hikari_plugin_protocol::DEFAULT_PANEL_ICON;
use hikari_settings::{SettingValue, ids};
use hikari_shell::controls::{Button, CheckBox, LinkButton, Popover, ToolButton};
use hikari_shell::{
    CommandAvailability, CommandRegistry, EmptyStateView, I18nEntity, PanelDescriptor,
    PanelRegistration, SettingsHandle, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use serde_json::{Value, json};

use crate::controller::{
    PluginDetailsViewModel, PluginsPanelController, PluginsTab, SelectedPluginTarget,
};
use crate::installing::{ask_uninstall, edit_installed, pick_plugin_package, roll_back, tell};
use crate::market::{MarketStatus, MarketplaceHandle, setting};
use crate::market_view::{MarketView, t};
use crate::marketplace::Offer;
use crate::runtime::PluginRuntimeGlobal;
use crate::wiring::{
    COMMAND_INSTALL_DEV, COMMAND_INSTALL_FILE, PluginsPanelRequest, PluginsUnsandboxed,
    report_error, set_plugin_enabled,
};

pub const PANEL_PLUGINS: &str = "Plugins";
pub const CMD_OPEN_PLUGIN_SETTINGS: &str = "PLUGINS_OPEN_SETTINGS";

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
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

fn tr_fmt(
    i18n: &Option<Entity<I18nEntity>>,
    cx: &App,
    key: &str,
    args: &FluentArgs<'_>,
) -> SharedString {
    with_i18n(i18n, cx, |r| SharedString::from(r.format(key, args)))
}

fn set_setting(id: &str, on: bool, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
        let _ = settings.update(cx, |settings, cx| {
            settings.set(id, SettingValue::Bool(on), cx)
        });
    }
}

fn bar(
    icon_role: &str,
    error: bool,
    text: SharedString,
    buttons: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let (normal, accent) = if error {
        (roles.danger(), roles.danger())
    } else {
        (roles.text(), roles.accent())
    };
    let icon = IconBridge::try_global(cx)
        .and_then(|icons| icons.icon_element(icon_role, px(16.0), normal, accent, false, window));
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .py(px(6.0))
        .pl(px(10.0))
        .pr(px(6.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_y_1()
        .border_color(colour_to_rgba(roles.line()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .children(icon)
                .child(div().flex_1().min_w_0().child(text)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(8.0))
                .children(buttons),
        )
        .into_any_element()
}

/// Dockable right-side-bar Plugins extensions view (#1657).
pub struct PluginsPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: PluginsPanelController,
    market: Option<Entity<MarketView>>,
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

    /// What waits for the user's decision about a plugin.
    fn bars(
        &self,
        details: &PluginDetailsViewModel,
        offer: &Offer,
        downloading: Option<bool>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(market) = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone()) else {
            return Vec::new();
        };
        let id = details.id.clone();
        let fetch = |button: &'static str, label: SharedString, last_good: bool| {
            let (market, id) = (market.clone(), id.clone());
            Button::new(button, label)
                .min_width(0.0)
                .disabled(downloading.is_some())
                .on_click(move |_, _, cx| {
                    market.update(cx, |market, cx| {
                        if last_good {
                            market.download_last_good(&id, cx);
                        } else {
                            market.download(&id, cx);
                        }
                    });
                })
                .into_any_element()
        };
        let mut bars = Vec::new();
        if offer.can_move && !self.not_now.contains(&id) {
            let plugin = id.clone();
            let not_now = Button::new("pluginMoveNotNow", t(cx, "plugins-not-now", &[]))
                .min_width(0.0)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.not_now.insert(plugin.clone());
                    cx.notify();
                }));
            let label = t(cx, "plugins-move-to-the-marketplace", &[]);
            let buttons = vec![
                not_now.into_any_element(),
                fetch("pluginMove", label, false),
            ];
            let text = t(cx, "plugins-is-in-the-marketplace-signed", &[&details.name]);
            bars.push(bar("marketplace", false, text, buttons, window, cx));
        }
        if let Some(reason) = &details.revoked_reason {
            let mut buttons = Vec::new();
            if !details.last_good.is_empty() {
                let label = t(cx, "plugins-install-cdc12bbe", &[&details.last_good]);
                buttons.push(fetch("pluginInstallLastGood", label, true));
            }
            let plugin = id.clone();
            let label = t(cx, "plugins-uninstall-3361dfee", &[]);
            let uninstall = Button::new("pluginRevokedUninstall", label)
                .min_width(0.0)
                .on_click(move |_, _, cx| ask_uninstall(&plugin, cx));
            buttons.push(uninstall.into_any_element());
            let words = [details.version.as_str(), reason.as_str()];
            let text = t(cx, "plugins-the-marketplace-revoked-version-so", &words);
            bars.push(bar("notice-error", true, text, buttons, window, cx));
        } else if !details.held.is_empty() {
            let label = if downloading == Some(true) {
                t(cx, "plugins-downloading-f881517a", &[])
            } else {
                t(cx, "plugins-review", &[])
            };
            let buttons = vec![fetch("pluginHeldReview", label, false)];
            let words = [details.held.as_str(), details.version.as_str()];
            let text = t(cx, "plugins-asks-for-more-than-does", &words);
            bars.push(bar("plugin-update", false, text, buttons, window, cx));
        }
        bars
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
            div()
                .max_w(px(300.0))
                .pl(px(22.0))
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
                    let section = json!({ "section": "updates.plugins" });
                    let _ = CommandRegistry::dispatch_global(
                        CMD_OPEN_PLUGIN_SETTINGS,
                        &section,
                        Some(window),
                        cx,
                    );
                }),
            );
        Some(popover.into_any_element())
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

        let market = cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone());
        let offer = market
            .as_ref()
            .map(|market| market.read(cx).offer(&details.id))
            .unwrap_or_default();
        let downloading = market.as_ref().and_then(|market| {
            let downloading = market.read(cx).downloading()?;
            Some(downloading == details.id)
        });
        let revoked = details.revoked_reason.is_some();

        let mut pane = div()
            .id("plugins-details-pane")
            .flex_none()
            .max_h(relative(0.6))
            .overflow_y_scroll()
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
        pane = pane.children(self.bars(details, &offer, downloading, window, cx));
        if let Some(previous) = details.rollback_version.as_ref().filter(|_| !revoked) {
            let plugin = details.id.clone();
            let label = t(cx, "plugins-roll-back-to", &[previous]);
            let link = LinkButton::new("pluginRollBack", label)
                .icon("undo")
                .on_click(move |_, _, cx| roll_back(&plugin, cx));
            pane = pane.child(div().flex().child(link));
        }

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

        if let Some(error) = &details.last_error {
            pane = pane.child(div().text_xs().text_color(danger).child(error.clone()));
        }

        let unsandboxed = cx
            .try_global::<PluginsUnsandboxed>()
            .is_some_and(|unsandboxed| unsandboxed.0);
        if unsandboxed && details.runs_code {
            let warning = colour_to_rgba(roles.warning());
            let note = tr(&self.i18n, cx, "plugins-hikarisub-keeps-it-to-these");
            pane = pane.child(div().text_xs().text_color(warning).child(note));
        }

        let button = |id: &'static str, label: &str| {
            Button::new(id, tr(&self.i18n, cx, label)).min_width(0.0)
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]));
        let plugin = details.id.clone();
        let next_enabled = !details.enabled;
        let toggle = if details.enabled {
            button("plugins-detail-toggle", "plugins-off")
        } else {
            button("plugins-detail-toggle", "plugins-on").primary()
        };
        actions = actions.child(toggle.disabled(revoked).on_click(move |_, _, cx| {
            if let Err(err) = set_plugin_enabled(&plugin, next_enabled, cx) {
                report_error("plugins-plugin-not-changed", &err, cx);
            }
            cx.refresh_windows();
        }));

        if details.has_settings_link {
            let section = details.settings_target_section.clone();
            let settings = button("plugins-detail-settings-link", "plugins-settings-ellipsis");
            actions = actions.child(settings.on_click(move |_, window, cx| {
                if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
                    rt.with_state_mut(|st, _| st.pending_settings_open = Some(section.clone()));
                }
                let _ = CommandRegistry::dispatch_global(
                    CMD_OPEN_PLUGIN_SETTINGS,
                    &json!({ "section": section }),
                    Some(window),
                    cx,
                );
            }));
        }

        if details.marked_lines > 0 {
            let plugin = details.id.clone();
            let clear = button("plugins-detail-clear-marks", "plugins-clear-marks");
            actions = actions.child(clear.on_click(move |_, _, cx| {
                if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
                    rt.with_state_mut(|st, _| st.clear_plugin_marks(&plugin));
                }
                cx.refresh_windows();
            }));
        }

        if let (Some(version), Some(market)) = (&offer.update, market.clone()) {
            let plugin = details.id.clone();
            let label = if downloading == Some(true) {
                t(cx, "plugins-downloading-f881517a", &[])
            } else {
                t(cx, "plugins-update-to", &[version])
            };
            let update = Button::new("pluginUpdate", label)
                .icon("plugin-update")
                .min_width(0.0)
                .disabled(downloading.is_some());
            actions = actions.child(update.on_click(move |_, _, cx| {
                market.update(cx, |market, cx| market.download(&plugin, cx));
            }));
        }
        if !details.is_dev {
            let plugin = details.id.clone();
            let update = button("pluginUpdateFromFile", "plugins-update-from-file");
            actions = actions.child(update.icon("plugin-update").on_click(move |_, _, cx| {
                if let Err(err) = pick_plugin_package(Some(plugin.clone()), cx) {
                    report_error("plugins-plugin-not-changed", &err.to_string(), cx);
                }
            }));
        }
        let plugin = details.id.clone();
        let label = if details.is_dev {
            "plugins-unload-85f14665"
        } else {
            "plugins-uninstall-3361dfee"
        };
        let uninstall = button("pluginUninstall", label).danger();
        actions = actions.child(uninstall.on_click(move |_, _, cx| ask_uninstall(&plugin, cx)));

        if details.from_marketplace && market.is_some() {
            let plugin = details.id.clone();
            let label = t(cx, "plugins-install-updates-automatically", &[]);
            let automatic = CheckBox::new("pluginAutoUpdate", label)
                .checked(details.auto_update)
                .disabled(!setting(ids::PLUGINS_AUTO_UPDATE, cx))
                .on_toggle(move |on, _, cx| {
                    let done = edit_installed(&plugin, cx, |plugin| plugin.auto_update = on);
                    if let Err(why) = done {
                        tell("plugins-plugin-not-changed", why, cx);
                    }
                });
            pane = pane.child(automatic);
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
        self.take_request(window, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let select = colour_to_rgba(roles.select());
        let control = colour_to_rgba(roles.control());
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
        let tab_bar = div()
            .id("plugins-panel-tabs")
            .flex()
            .flex_wrap()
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
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            if let Some(market) = this.market_view(window, cx) {
                                this.controller.set_tab(PluginsTab::Marketplace);
                                window.prevent_default();
                                market.update(cx, |market, cx| market.open(window, cx));
                                cx.notify();
                            }
                        }),
                    )
                    .child(marketplace_tab_label),
            )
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
            self.controller.choose_a_plugin(st);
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
                return root
                    .children(self.market_view(window, cx))
                    .into_any_element();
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
