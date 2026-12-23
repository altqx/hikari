use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, SharedString, div};
use hikari_shell::controls::Button;

use super::details::{copy_button, error_box, row};
use crate::market_view::{heading, t};
use crate::program_control::{PluginProgramControls, PluginProgramState};
use crate::runtime::ManagedPluginSnapshot;

pub(super) fn stopped_servers(plugin: &ManagedPluginSnapshot, cx: &App) -> Vec<AnyElement> {
    let Some(control) = PluginProgramControls::of(cx) else {
        return Vec::new();
    };
    let stopped = control.stopped_servers(&plugin.id).into_iter();
    stopped
        .map(|server| {
            let (control, id) = (Rc::clone(&control), plugin.id.clone());
            let server_id = server.id.clone();
            let again = Button::new(
                SharedString::from(format!("pluginServerStartAgain_{}", server.id)),
                t(cx, "plugins-start-again", &[]),
            )
            .icon("restart")
            .min_width(0.0)
            .on_click(move |_, _, _| control.start_server_again(&id, &server_id));
            let copy = copy_button(
                format!("pluginServerCopy_{}", server.id),
                server.reason.clone(),
                cx,
            );
            let title = t(cx, "plugins-stopped-a051c57e", &[&server.title]);
            error_box(title, server.reason, cx)
                .child(row(cx).flex_wrap().child(again).child(copy))
                .into_any_element()
        })
        .collect()
}

pub(super) fn programs(plugin: &ManagedPluginSnapshot, cx: &App) -> Vec<AnyElement> {
    let Some(control) = PluginProgramControls::of(cx) else {
        return Vec::new();
    };
    let programs = control.programs(&plugin.id, &plugin.manifest);
    if programs.is_empty() {
        return Vec::new();
    }
    let mut shown = vec![heading(t(cx, "plugins-programs", &[]))];
    shown.extend(programs.into_iter().map(|program| {
        let title = program.title.as_str();
        let is_missing = matches!(program.state, PluginProgramState::Missing { .. });
        let can_download = is_missing && plugin.revoked_reason.is_none();
        let text = match program.state {
            PluginProgramState::Ready => title.to_owned().into(),
            PluginProgramState::Unavailable => t(cx, "plugins-isn-t-available-for-this", &[title]),
            PluginProgramState::Downloading => t(cx, "plugins-downloading-4aa09d1c", &[title]),
            PluginProgramState::Missing { problem: None } => {
                t(cx, "plugins-isn-t-downloaded", &[title])
            }
            PluginProgramState::Missing {
                problem: Some(problem),
            } => problem.into(),
        };
        let line = row(cx).child(div().flex_1().min_w_0().child(text));
        if !can_download {
            return line.into_any_element();
        }
        let (control, id) = (Rc::clone(&control), plugin.id.clone());
        let manifest = plugin.manifest.clone();
        let download = Button::new(
            SharedString::from(format!("pluginDownloadPrograms_{}", program.id)),
            t(cx, "plugins-download-now", &[]),
        )
        .icon("check-updates")
        .min_width(0.0)
        .tooltip(t(
            cx,
            "plugins-downloads-the-programs-needs",
            &[&plugin.name],
        ))
        .on_click(move |_, _, _| control.download(&id, &manifest));
        line.child(download).into_any_element()
    }));
    shown
}
