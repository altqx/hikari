use gpui::prelude::*;
use gpui::{AnyElement, App, Context, SharedString, Window, div, px};
use hikari_shell::controls::Button;

use super::details::row;
use super::{PluginsPanelView, run_command};
use crate::market_view::{Colours, icon, t};
use crate::wiring::PluginsPanelRequest;

const TRUST_PROJECT: &str = "project.trust";

/// What the panel says about the Project of its window.
#[derive(Default)]
pub(super) struct ProjectNeeds {
    pub(super) is_locked: bool,
    pub(super) missing: Vec<String>,
}

fn trust_row(window: &Window, cx: &App) -> AnyElement {
    let trust = Button::new(
        "pluginTrustProject",
        t(cx, "plugins-trust-this-folder-to-use", &[]),
    )
    .min_width(0.0)
    .on_click(|_, window, cx| run_command(TRUST_PROJECT, window, cx));
    let why = t(cx, "plugins-this-project-turns-plugins-on", &[]);
    row(cx)
        .flex_wrap()
        .gap(px(6.0))
        .children(icon("untrusted", 16.0, window, cx))
        .child(
            div()
                .flex_1()
                .min_w(px(120.0))
                .text_color(Colours::active(cx).muted)
                .child(why),
        )
        .child(trust)
        .into_any_element()
}

fn missing_row(plugin: &str, cx: &mut Context<PluginsPanelView>) -> AnyElement {
    let search = plugin.to_owned();
    let install = Button::new(
        SharedString::from(format!("pluginInstallMissing_{plugin}")),
        t(cx, "plugins-install-from-the-marketplace", &[]),
    )
    .min_width(0.0)
    .on_click(cx.listener(move |_, _, _, cx| {
        cx.set_global(PluginsPanelRequest::Market {
            search: search.clone(),
            category: String::new(),
            listing: None,
        });
        cx.notify();
    }));
    let text = t(cx, "plugins-this-project-uses-which-isn", &[plugin]);
    row(cx)
        .flex_wrap()
        .gap(px(6.0))
        .child(div().flex_1().min_w(px(120.0)).child(text))
        .child(install)
        .into_any_element()
}

pub(super) fn project_rows(
    needs: &ProjectNeeds,
    window: &Window,
    cx: &mut Context<PluginsPanelView>,
) -> Vec<AnyElement> {
    let trust = needs.is_locked.then(|| trust_row(window, cx));
    let missing = needs.missing.iter().map(|plugin| missing_row(plugin, cx));
    trust.into_iter().chain(missing).collect()
}
