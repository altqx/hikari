use gpui::{AnyView, App, AppContext as _, Context, Render, Window, div, prelude::*, px};
use hikari_settings::WindowId;
use hikari_shell::controls::{BODY_TEXT, Button, ControlColours, LinkButton, icon_element, rgba};
use hikari_shell::{LocaleDirectionExt as _, program_direction};

use crate::panels::{PanelStatus, panel_status};
use crate::processes::start_plugin;
use crate::wiring::{open_plugins_panel, plugin_name, report_error, set_plugin_enabled, tr};

const STAND_IN_WIDTH: f32 = 360.0;
const STAND_IN_ICON: f32 = 32.0;

struct PanelStandIn {
    status: PanelStatus,
    plugin: String,
    title: String,
}

impl Render for PanelStandIn {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let name = match self.status {
            PanelStatus::Missing => String::new(),
            _ => plugin_name(&self.plugin, cx),
        };
        div()
            .size_full()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .text_size(px(BODY_TEXT))
            .child(stand_in(
                &self.status,
                &self.plugin,
                &name,
                &self.title,
                window,
                cx,
            ))
    }
}

/// What a panel titled `title` in `window` shows while its plugin isn't on there; `None` while it is.
pub fn panel_stand_in(
    plugin: &str,
    panel: &str,
    title: &str,
    window: WindowId,
    cx: &mut App,
) -> Option<AnyView> {
    let status = panel_status(plugin, panel, window, cx);
    if status == PanelStatus::Running {
        return None;
    }
    let (plugin, title) = (plugin.to_owned(), title.to_owned());
    let view = cx.new(|_| PanelStandIn {
        status,
        plugin,
        title,
    });
    Some(view.into())
}

/// Says why a panel shows nothing of its plugin, and what the user can do about it.
pub(crate) fn stand_in(
    status: &PanelStatus,
    plugin: &str,
    plugin_name: &str,
    title: &str,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let c = ControlColours::active(cx);
    let plugin = plugin.to_owned();
    let named = |id: &str| {
        let name = if plugin_name.is_empty() {
            tr(cx, "plugins-its-plugin", &[])
        } else {
            plugin_name.to_owned()
        };
        tr(cx, id, &[("arg1", name)])
    };
    let (says, detail, action, action_icon, troubled) = match status {
        PanelStatus::Missing => (
            named("plugins-isn-t-installed"),
            tr(
                cx,
                "plugins-the-layout-keeps-this-place",
                &[("arg1", title.to_owned())],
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
        PanelStatus::OffInProject => (
            named("plugins-is-turned-off-by-this-project"),
            String::new(),
            "plugins-open-plugins",
            "plugins",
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
    let status = status.clone();
    let (act_on, details_of) = (plugin.clone(), plugin);
    let action = Button::new("pluginPanelAction", tr(cx, action, &[]))
        .icon(action_icon)
        .on_click(move |_, _, cx| match &status {
            PanelStatus::Missing | PanelStatus::OffInProject => {
                open_plugins_panel(Some(&act_on), cx);
            }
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
                .max_w(px(STAND_IN_WIDTH))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.0))
                .text_center()
                .children(icon_element(icon, STAND_IN_ICON, tint, false, window, cx))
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
