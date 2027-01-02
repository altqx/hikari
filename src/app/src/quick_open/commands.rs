use std::cmp::Ordering;
use std::collections::BTreeMap;

use gpui::App;
use hikari_automation_ui::{AutomationRuntimeHandle, macro_command_id};
use hikari_hotkeys::shown_keys;
use hikari_i18n::I18n;
use hikari_lua_protocol::ScriptState;
use hikari_panel_grid::context_menu::{GridMenuToggles, grid_row_menu};
use hikari_panel_grid::{column_menu_items, grid_panel_menu};
use hikari_plugins_ui::palette_commands;
use hikari_shell::{
    CommandAvailability, CommandRegistry, I18nHandle, KeymapHandle, MenuItem, command_label,
    default_menu_bar, hotkey_window_label, parse_mnemonic,
};
use hikari_text_services::collate;
use hikari_workspace::quick_pick::QuickPickItem;

use super::{Listing, Target, recent_commands, tr};

const NOT_AVAILABLE: &str = "quick-pick-not-available-here";

type MenuPaths = BTreeMap<String, String>;

fn collect_paths(items: &[MenuItem], path: &[String], i18n: &I18n, out: &mut MenuPaths) {
    for item in items {
        let command = match item {
            MenuItem::Command { command_id, .. } => command_id,
            MenuItem::Literal(row) => &row.command_id,
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                let mut inner = path.to_vec();
                inner.push(menu_text(label_ftl, i18n));
                collect_paths(items, &inner, i18n, out);
                continue;
            }
            _ => continue,
        };
        out.entry(command.to_string())
            .or_insert_with(|| path.join(" › "));
    }
}

fn menu_text(label_ftl: &str, i18n: &I18n) -> String {
    parse_mnemonic(&i18n.get(label_ftl)).text.into_owned()
}

fn menu_paths(i18n: &I18n) -> MenuPaths {
    let mut out = MenuPaths::new();
    for menu in default_menu_bar().menus {
        collect_paths(
            &menu.items,
            &[menu_text(&menu.label_ftl, i18n)],
            i18n,
            &mut out,
        );
    }
    let row_menu = grid_row_menu(i18n, 1, GridMenuToggles::default());
    for (title, items) in [
        ("quick-pick-grid-menu", row_menu),
        ("quick-pick-grid-header-menu", column_menu_items()),
        ("quick-pick-grid-options", grid_panel_menu(Vec::new(), true)),
    ] {
        collect_paths(&items, &[menu_text(title, i18n)], i18n, &mut out);
    }
    out
}

fn command_items(cx: &App) -> Vec<QuickPickItem> {
    let registry = cx.global::<CommandRegistry>();
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    let keymap = cx.try_global::<KeymapHandle>().map(|h| h.0.read(cx));
    let paths = menu_paths(i18n);
    let mut items = Vec::new();
    for id in registry.command_ids() {
        let Some(descriptor) = registry.descriptor(id) else {
            continue;
        };
        let Some(label) = descriptor
            .legacy_id
            .and_then(|n| command_label(n, i18n, cx))
        else {
            continue;
        };
        let reason = match registry.availability(id, cx) {
            CommandAvailability::Hidden => continue,
            CommandAvailability::Enabled if registry.has_handler(id) => None,
            CommandAvailability::Disabled(Some(reason)) => Some(reason),
            _ => Some(NOT_AVAILABLE),
        };
        let mut item = QuickPickItem::new(id, label);
        item.description = match paths.get(id) {
            Some(path) => path.clone(),
            None => hotkey_window_label(descriptor.window, i18n).into_owned(),
        };
        item.shortcut = keymap
            .and_then(|keymap| keymap.accel_of(id, descriptor.window))
            .map(shown_keys)
            .unwrap_or_default();
        item.disabled = reason.map_or(String::new(), |reason| i18n.get(reason).into_owned());
        items.push(item);
    }
    items
}

pub(super) fn check_macros(cx: &mut App) {
    if let Some(runtime) = cx.try_global::<AutomationRuntimeHandle>() {
        let runtime = runtime.0.clone();
        runtime.update(cx, |runtime, cx| runtime.menu_opened(cx));
    }
}

fn macro_items(cx: &App) -> (Vec<QuickPickItem>, bool) {
    let Some(runtime) = cx.try_global::<AutomationRuntimeHandle>() else {
        return (Vec::new(), false);
    };
    let runtime = runtime.0.read(cx);
    let registry = cx.global::<CommandRegistry>();
    let mut items = Vec::new();
    let mut checking = false;
    for script in runtime.scripts() {
        if !matches!(script.state, ScriptState::Ready | ScriptState::Running) {
            continue;
        }
        for (ordinal, script_macro) in script.info.macros.iter().enumerate() {
            let id = macro_command_id(&script.path, ordinal);
            let check = runtime.macro_check(&script.path, ordinal, cx);
            checking |= check.note.is_some();
            let mut item = QuickPickItem::new(&id, &script_macro.name);
            item.description = tr("quick-pick-automation", cx);
            item.tooltip = check.help.unwrap_or_default();
            item.checked = check.active;
            item.disabled = match check.reason {
                Some(reason) => reason,
                None if registry.availability(&id, cx).is_enabled() => String::new(),
                None => tr(NOT_AVAILABLE, cx),
            };
            items.push(item);
        }
    }
    (items, checking)
}

fn plugin_items(cx: &App) -> Vec<QuickPickItem> {
    let menu = tr("quick-pick-automation", cx);
    let commands = palette_commands(cx).into_iter();
    commands
        .map(|command| QuickPickItem {
            description: format!("{menu} › {}", command.plugin_name),
            tooltip: command.description,
            icon: command.icon,
            disabled: command.unavailable.unwrap_or_default(),
            ..QuickPickItem::new(command.id, command.title)
        })
        .collect()
}

fn aimed_at(
    items: Vec<QuickPickItem>,
    target: impl Fn(String) -> Target,
) -> impl Iterator<Item = (QuickPickItem, Target)> {
    items.into_iter().map(move |item| {
        let target = target(item.id.clone());
        (item, target)
    })
}

fn by_name(a: &QuickPickItem, b: &QuickPickItem) -> Ordering {
    match (tag_button_number(&a.id), tag_button_number(&b.id)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => collate(&a.label, &b.label),
    }
}

fn tag_button_number(id: &str) -> Option<usize> {
    id.strip_prefix("EDITBOX_TAG_BUTTON")?.parse().ok()
}

pub(super) fn commands(cx: &App) -> Listing {
    let recent = recent_commands(cx);
    let (macros, checking) = macro_items(cx);
    let (mut used, mut rest): (Vec<_>, Vec<_>) = aimed_at(command_items(cx), Target::Command)
        .chain(aimed_at(macros, Target::Command))
        .chain(aimed_at(plugin_items(cx), Target::PluginCommand))
        .partition(|(item, _)| recent.contains(&item.id));
    used.sort_by_key(|(item, _)| recent.iter().position(|id| *id == item.id));
    rest.sort_by(|(a, _), (b, _)| by_name(a, b));
    let rest_group = if used.is_empty() {
        String::new()
    } else {
        tr("quick-pick-all-commands", cx)
    };
    for (rank, (item, _)) in used.iter_mut().enumerate() {
        item.rank = i32::try_from(rank).ok();
        item.group = Some(tr("quick-pick-recently-used", cx));
    }
    for (item, _) in &mut rest {
        item.rank = Some(1000);
        item.group = Some(rest_group.clone());
    }
    Listing {
        entries: used.into_iter().chain(rest).collect(),
        empty: tr("quick-pick-no-matching-commands", cx),
        foot: String::new(),
        checking,
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_hotkeys::{hotkey_name, is_retired_hotkey};
    use hikari_shell::{I18nEntity, install_shell_globals};

    use super::*;

    #[gpui::test]
    fn every_command_has_a_label_and_only_named_ones_are_listed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
            cx.global_mut::<CommandRegistry>().set_ai_enabled(true);

            let items = command_items(cx);
            for item in &items {
                assert!(
                    !item.label.is_empty() && item.label != item.id,
                    "{}",
                    item.id
                );
            }
            let listed: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
            let registry = cx.global::<CommandRegistry>();
            let named = registry.command_ids().iter().filter(|id| {
                let number = registry
                    .descriptor(id)
                    .and_then(|command| command.legacy_id);
                number.is_some_and(|n| hotkey_name(n).is_some() && !is_retired_hotkey(n))
            });
            assert_eq!(listed, named.map(String::as_str).collect::<Vec<_>>());
        });
    }
}
