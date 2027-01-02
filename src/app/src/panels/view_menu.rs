use gpui::App;
use hikari_settings::Tier;
use hikari_shell::menu_ids::{
    VIEW_LAYOUT_MANAGE, VIEW_LAYOUT_RESET, VIEW_LAYOUT_RESTORE_PREVIOUS, VIEW_LAYOUT_SAVE_AS,
    panel_close_command, panel_float_command, panel_show_command,
};
use hikari_shell::{LAYOUT_PRESETS, MenuItem, active_shell_window, register_submenu_provider};

use super::commands::VIEW_LAYOUT_APPLY_SAVED;
use super::saved::LayoutSource;
use super::{
    current_preset, current_saved_layout, dock, i18n, ids, is_locked, registered, saved_layout_rows,
};

const PANEL_SUBMENUS: [(&str, &str); 31] = [
    ("view-panels-video", ids::VIDEO),
    ("view-panels-audio", ids::AUDIO),
    ("view-panels-grid", ids::GRID),
    ("view-panels-line-editor", ids::EDITOR),
    ("view-panels-original-text", ids::ORIGINAL),
    ("view-panels-reference", ids::REFERENCE),
    ("view-panels-shift-times", ids::TIMING),
    ("view-panels-timing-postprocessor", ids::POSTPROCESSOR),
    ("view-panels-remove-tags", ids::REMOVE_TAGS),
    ("view-panels-attachments", ids::ATTACHMENTS),
    ("view-panels-kanji-timer", ids::KANJI_TIMER),
    ("view-panels-history", ids::HISTORY),
    ("view-panels-find", ids::SEARCH),
    ("view-panels-select-lines", ids::SELECT_LINES),
    ("view-panels-spellchecker", ids::SPELLCHECKER),
    ("view-panels-styles", ids::STYLES),
    ("view-panels-problems", ids::QC_NOTES),
    ("view-panels-template-editor", ids::TEMPLATE),
    ("view-panels-automation", ids::AUTOMATION),
    ("view-panels-explorer", ids::EXPLORER),
    ("view-panels-source-control", ids::SOURCE_CONTROL),
    ("view-panels-pull-requests", ids::PULL_REQUESTS),
    ("view-panels-export", ids::EXPORT),
    ("view-panels-chapters", ids::CHAPTERS),
    ("view-panels-mux-queue", ids::MUX_QUEUE),
    ("view-panels-log", ids::LOG),
    ("view-panels-review", ids::REVIEW),
    ("view-panels-agent", ids::AGENT),
    ("view-panels-graph", ids::NODE_GRAPH),
    ("view-panels-node", ids::NODE_INSPECTOR),
    ("view-panels-source-lines", ids::NODE_SOURCES),
];

pub(super) fn panels() -> impl Iterator<Item = &'static str> {
    PANEL_SUBMENUS.into_iter().map(|(_, panel)| panel)
}

pub(super) fn register(cx: &mut App) {
    for (submenu, panel) in PANEL_SUBMENUS {
        register_submenu_provider(cx, submenu, move |cx| panel_rows(panel, cx));
    }
    register_submenu_provider(cx, "view-layout", layout_rows);
}

pub(super) fn panel_rows(panel: &str, cx: &mut App) -> Vec<MenuItem> {
    if !registered(panel, cx) {
        return Vec::new();
    }
    let Some(i18n) = i18n(cx) else {
        return Vec::new();
    };
    let i18n = i18n.read(cx);
    let floating = dock(active_shell_window(cx), cx)
        .is_some_and(|d| d.read(cx).floating_host().read(cx).floats_alone(panel));
    let (float_label, float_icon) = if floating {
        ("main-window-dock", "panel-dock")
    } else {
        ("main-window-float", "panel-float")
    };
    vec![
        MenuItem::literal(
            panel_show_command(panel),
            i18n.get("main-window-show").into_owned(),
        )
        .icon("show")
        .into(),
        MenuItem::literal(
            panel_float_command(panel),
            i18n.get(float_label).into_owned(),
        )
        .icon(float_icon)
        .into(),
        MenuItem::Separator,
        MenuItem::literal(
            panel_close_command(panel),
            i18n.get("main-window-close").into_owned(),
        )
        .icon("tab-close")
        .into(),
    ]
}

pub(crate) fn layout_rows(cx: &mut App) -> Vec<MenuItem> {
    let window = active_shell_window(cx);
    let current = current_saved_layout(window, cx);
    let locked = is_locked(window, cx);
    let (rows, has_project) = saved_layout_rows(window, cx);
    let hidden_reason = text("workspace-hidden-by-the-project-s-7919a9ee", cx);
    let saved: Vec<MenuItem> = rows
        .into_iter()
        .map(|row| {
            let checked = !row.hidden
                && current
                    .as_deref()
                    .is_some_and(|c| super::saved::same_name(c, &row.name));
            let mut item = MenuItem::literal(VIEW_LAYOUT_APPLY_SAVED, row.name.clone())
                .args(serde_json::json!({ "name": row.name }))
                .radio(checked)
                .enabled(!locked && row.can_apply());
            let icon = match row.source {
                LayoutSource::Plugin(_) => Some("plugins"),
                LayoutSource::Tier(Tier::Project) => has_project.then_some("project"),
                LayoutSource::Tier(Tier::Mine) => has_project.then_some("mine"),
            };
            if let Some(icon) = icon {
                item = item.icon(icon);
            }
            if row.hidden {
                item = item.detail(hidden_reason.clone());
            }
            item.into()
        })
        .collect();
    let preset = current
        .is_none()
        .then(|| current_preset(window, cx))
        .flatten();
    LAYOUT_PRESETS
        .iter()
        .map(|(name, id, label_ftl)| {
            MenuItem::literal(*id, text(label_ftl, cx))
                .radio(preset.as_deref() == Some(*name))
                .into()
        })
        .chain(saved)
        .chain([
            MenuItem::Separator,
            MenuItem::literal(
                VIEW_LAYOUT_SAVE_AS,
                text("workspace-save-layout-as-6ca35613", cx),
            )
            .icon("layout-save")
            .into(),
            MenuItem::literal(VIEW_LAYOUT_RESET, text("workspace-reset-this-layout", cx))
                .icon("layout-reset")
                .into(),
            MenuItem::literal(
                VIEW_LAYOUT_RESTORE_PREVIOUS,
                text("workspace-restore-the-previous-layout", cx),
            )
            .icon("layout-restore")
            .into(),
            MenuItem::literal(VIEW_LAYOUT_MANAGE, text("workspace-manage-layouts", cx))
                .icon("layout-manage")
                .into(),
            MenuItem::Separator,
            lock_layout_row("hotkeys-lock-layout", cx),
        ])
        .collect()
}

pub(super) fn text(ftl: &str, cx: &App) -> String {
    i18n(cx)
        .map(|i18n| i18n.read(cx).get(ftl).into_owned())
        .unwrap_or_default()
}

pub(super) fn lock_layout_row(label_ftl: &str, cx: &App) -> MenuItem {
    MenuItem::literal("GLOBAL_TOGGLE_LOCK_LAYOUT", text(label_ftl, cx))
        .closes_menu()
        .into()
}
