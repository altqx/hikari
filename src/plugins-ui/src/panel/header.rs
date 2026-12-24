use std::rc::Rc;

use gpui::accesskit::Role;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, FontWeight, SharedString, Window, canvas, div, px};
use hikari_settings::ids;
use hikari_shell::controls::{Button, ToolButton};
use hikari_shell::{
    ContextMenuSpec, EmptyStateView, LiteralMenuItem, LocaleDirectionExt as _, MenuItem,
    program_direction, show_context_menu,
};
use hikari_theme::ThemeMetrics;

use super::{PluginsPanelView, open_setting, set_setting};
use crate::controller::PluginsTab;
use crate::installing::{no_user_folder, plugin_installer, tell};
use crate::market::{MarketStatus, Marketplace, MarketplaceHandle, setting};
use crate::market_view::t;
use crate::wiring::{COMMAND_INSTALL_DEV, COMMAND_INSTALL_FILE, COMMAND_SAVE_THEME_COPY};

const OPEN_FOLDER: &str = "plugins.menu.open_folder";
const CHECK_NOW: &str = "plugins.menu.check_now";
const CHECK_DAILY: &str = "plugins.menu.check_daily";
const INSTALL_UPDATES: &str = "plugins.menu.install_updates";
const SHOW_SETTINGS: &str = "plugins.menu.settings";

fn market(cx: &App) -> Option<Entity<Marketplace>> {
    cx.try_global::<MarketplaceHandle>().map(|m| m.0.clone())
}

fn open_plugins_folder(cx: &mut App) {
    let Some(installer) = plugin_installer(cx) else {
        tell("plugins-open-plugins-folder", no_user_folder(cx), cx);
        return;
    };
    let folder = &installer.folders().plugins;
    match std::fs::create_dir_all(folder) {
        Ok(()) => cx.open_with_system(folder),
        Err(why) => tell("plugins-open-plugins-folder", why.to_string(), cx),
    }
}

fn menu_rows(cx: &App) -> Vec<MenuItem> {
    let row = |id: &'static str, label: &str| LiteralMenuItem::new(id, t(cx, label, &[]));
    let mut rows = vec![
        row(COMMAND_INSTALL_FILE, "plugins-install-from-file")
            .icon("plugin-install")
            .into(),
        row(COMMAND_INSTALL_DEV, "plugins-install-dev-plugin")
            .icon("folder-open")
            .into(),
        row(COMMAND_SAVE_THEME_COPY, "plugins-save-a-copy-as-a")
            .icon("theme")
            .into(),
        MenuItem::Separator,
        row(OPEN_FOLDER, "plugins-open-plugins-folder")
            .icon("folder-open")
            .enabled(plugin_installer(cx).is_some())
            .into(),
    ];
    let Some(market) = market(cx) else {
        return rows;
    };
    let checks = setting(ids::PLUGINS_CHECK_UPDATES, cx);
    let loading = *market.read(cx).status() == MarketStatus::Loading;
    rows.extend([
        MenuItem::Separator,
        row(CHECK_NOW, "plugins-check-for-updates")
            .icon("check-updates")
            .enabled(!loading)
            .into(),
        row(CHECK_DAILY, "plugins-check-for-plugin-updates")
            .checked(checks)
            .closes_menu()
            .enabled(true)
            .description(t(cx, "plugins-at-start-and-once-a", &[]))
            .into(),
        row(INSTALL_UPDATES, "plugins-install-updates-automatically")
            .checked(setting(ids::PLUGINS_AUTO_UPDATE, cx))
            .closes_menu()
            .enabled(checks)
            .description(t(cx, "plugins-only-for-marketplace-plugins-once", &[]))
            .into(),
        MenuItem::Separator,
        row(SHOW_SETTINGS, "plugins-also-in-settings-updates-and")
            .icon("settings")
            .enabled(true)
            .into(),
    ]);
    rows
}

fn choose_menu_row(row: &str, window: &mut Window, cx: &mut App) -> bool {
    match row {
        OPEN_FOLDER => open_plugins_folder(cx),
        CHECK_NOW => check_for_updates(cx),
        CHECK_DAILY | INSTALL_UPDATES => {
            let id = match row {
                CHECK_DAILY => ids::PLUGINS_CHECK_UPDATES,
                _ => ids::PLUGINS_AUTO_UPDATE,
            };
            set_setting(id, !setting(id, cx), cx);
        }
        SHOW_SETTINGS => open_setting("hikarisub://settings/plugins.checkUpdates", window, cx),
        _ => return false,
    }
    true
}

pub(super) fn check_for_updates(cx: &mut App) {
    if let Some(market) = market(cx) {
        market.update(cx, |market, cx| market.refresh(cx));
    }
}

fn with_count(name: SharedString, count: usize) -> SharedString {
    if count == 0 {
        name
    } else {
        format!("{name}  {count}").into()
    }
}

impl PluginsPanelView {
    pub(super) fn title_row(&self, cx: &App) -> AnyElement {
        let anchor = Rc::clone(&self.menu_anchor);
        let under = Rc::clone(&anchor);
        let more = ToolButton::new(
            "pluginsMenu",
            "panel-menu",
            t(cx, "workspace-more-options", &[]),
        )
        .on_click(move |_, window, cx| {
            let Some(bounds) = under.get() else {
                return;
            };
            let spec = ContextMenuSpec::new(bounds.origin, menu_rows(cx))
                .below_right(bounds)
                .on_activate(|row, _, window, cx| choose_menu_row(row, window, cx));
            show_context_menu(window, cx, spec);
        });
        let place = canvas(
            move |bounds, _, _| anchor.set(Some(bounds)),
            |_, _, _, _| {},
        );
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .child(
                div()
                    .id("pluginsTitle")
                    .role(Role::Heading)
                    .aria_label(self.title.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(more)
                    .child(place.absolute().size_full()),
            )
            .into_any_element()
    }

    pub(super) fn view_row(&self, disabled: usize, cx: &Context<Self>) -> AnyElement {
        let market = market(cx);
        let updates = market
            .as_ref()
            .map_or(0, |market| market.read(cx).updates());
        let views = [
            (PluginsTab::Installed, "plugins-installed-4005b21d", 0),
            (PluginsTab::Marketplace, "plugins-marketplace", 0),
            (PluginsTab::Updates, "plugins-updates", updates),
            (PluginsTab::Disabled, "plugins-disabled", disabled),
        ];
        let needs_market =
            |view: PluginsTab| matches!(view, PluginsTab::Marketplace | PluginsTab::Updates);
        let buttons = views
            .into_iter()
            .filter(|(view, ..)| market.is_some() || !needs_market(*view))
            .map(|(view, name, count)| {
                let label = with_count(t(cx, name, &[]), count);
                Button::new(("pluginsView", view as usize), label)
                    .min_width(0.0)
                    .side_padding(8.0)
                    .checked(self.controller.tab == view)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_view(view, window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        div()
            .id("pluginManagerView")
            .role(Role::Group)
            .aria_label(self.title.clone())
            .flex()
            .flex_row_for(program_direction(cx))
            .flex_wrap()
            .gap(px(ThemeMetrics::SPACING[0]))
            .children(buttons)
            .into_any_element()
    }

    pub(super) fn nothing_installed(&self, cx: &Context<Self>) -> EmptyStateView {
        let text = t(cx, "plugins-no-plugins-installed-install-one", &[]);
        let empty = EmptyStateView::new(text).with_icon("plugins");
        if market(cx).is_none() {
            return empty;
        }
        let open = Button::new("pluginsOpenMarket", t(cx, "plugins-marketplace", &[]))
            .icon("marketplace")
            .on_click(cx.listener(|this, _, window, cx| {
                this.show_view(PluginsTab::Marketplace, window, cx);
            }));
        empty.with_button(open)
    }

    /// Why the view on show lists nothing, whatever the filter says.
    pub(super) fn empty_view(&self, cx: &Context<Self>) -> EmptyStateView {
        match self.controller.tab {
            PluginsTab::Disabled => {
                EmptyStateView::new(t(cx, "plugins-no-plugin-is-disabled", &[]))
                    .with_icon("plugins")
            }
            PluginsTab::Updates => self.no_updates(cx),
            PluginsTab::Installed | PluginsTab::Marketplace => self.nothing_installed(cx),
        }
    }

    fn no_updates(&self, cx: &App) -> EmptyStateView {
        let status = market(cx).map(|market| market.read(cx).status().clone());
        let text = match &status {
            Some(MarketStatus::Loading) => t(cx, "plugins-checking-for-updates", &[]),
            Some(MarketStatus::Failed(why)) => why.clone().into(),
            Some(MarketStatus::Ready) => t(cx, "plugins-every-plugin-is-up-to", &[]),
            Some(MarketStatus::Idle) | None => t(cx, "plugins-no-check-for-updates-yet", &[]),
        };
        let check = Button::new("pluginsCheckNow", t(cx, "plugins-check-for-updates", &[]))
            .icon("check-updates")
            .disabled(status == Some(MarketStatus::Loading))
            .on_click(|_, _, cx| check_for_updates(cx));
        EmptyStateView::new(text)
            .with_icon("plugin-update")
            .with_button(check)
    }

    fn show_view(&mut self, view: PluginsTab, window: &mut Window, cx: &mut Context<Self>) {
        if view != PluginsTab::Marketplace {
            self.controller.set_tab(view);
            if let Some(list) = &self.installed {
                window.focus(&list.focus, cx);
            }
        } else if let Some(market) = self.market_view(window, cx) {
            self.controller.set_tab(view);
            market.update(cx, |market, cx| market.open(window, cx));
        }
        cx.notify();
    }
}
