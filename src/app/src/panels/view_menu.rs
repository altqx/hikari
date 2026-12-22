use gpui::App;
use hikari_settings::Tier;
use hikari_shell::menu_ids::{
    LAYOUT_PRESET_COMMANDS, VIEW_LAYOUT_EDITING, VIEW_LAYOUT_KARAOKE, VIEW_LAYOUT_MANAGE,
    VIEW_LAYOUT_RESET, VIEW_LAYOUT_RESTORE_PREVIOUS, VIEW_LAYOUT_SAVE_AS, VIEW_LAYOUT_TIMING,
    VIEW_LAYOUT_TRANSLATION, VIEW_LAYOUT_TYPESETTING, panel_close_command, panel_float_command,
    panel_show_command,
};
use hikari_shell::{MenuItem, register_submenu_provider};

use super::commands::VIEW_LAYOUT_APPLY_SAVED;
use super::{
    Panels, current_preset, current_saved_layout, dock, ids, is_locked, registered,
    saved_layout_rows,
};

const PANEL_SUBMENUS: [(&str, &str); 21] = [
    ("view-panels-video", ids::VIDEO),
    ("view-panels-audio", ids::AUDIO),
    ("view-panels-grid", ids::GRID),
    ("view-panels-line-editor", ids::EDITOR),
    ("view-panels-original-text", ids::ORIGINAL),
    ("view-panels-reference", ids::REFERENCE),
    ("view-panels-shift-times", ids::TIMING),
    ("view-panels-timing-postprocessor", ids::POSTPROCESSOR),
    ("view-panels-history", ids::HISTORY),
    ("view-panels-find", ids::SEARCH),
    ("view-panels-spellchecker", ids::SPELLCHECKER),
    ("view-panels-styles", ids::STYLES),
    ("view-panels-problems", ids::QC_NOTES),
    ("view-panels-template-editor", ids::TEMPLATE),
    ("view-panels-automation", ids::AUTOMATION),
    ("view-panels-explorer", ids::EXPLORER),
    ("view-panels-log", ids::LOG),
    ("view-panels-agent", ids::AGENT),
    ("view-panels-graph", ids::NODE_GRAPH),
    ("view-panels-node", ids::NODE_INSPECTOR),
    ("view-panels-source-lines", ids::NODE_SOURCES),
];

pub(super) fn panels() -> impl Iterator<Item = &'static str> {
    let listed = PANEL_SUBMENUS.into_iter().map(|(_, panel)| panel);
    listed.chain([ids::REVIEW])
}

pub(super) fn register(cx: &mut App) {
    for (submenu, panel) in PANEL_SUBMENUS {
        register_submenu_provider(cx, submenu, move |cx| panel_rows(panel, cx));
    }
    register_submenu_provider(cx, "view-layout", layout_rows);
}

fn panel_rows(panel: &'static str, cx: &mut App) -> Vec<MenuItem> {
    if !registered(panel, cx) {
        return Vec::new();
    }
    let Some(panels) = cx.try_global::<Panels>() else {
        return Vec::new();
    };
    let i18n = panels.i18n.read(cx);
    let floating =
        dock(cx).is_some_and(|d| d.read(cx).floating_host().read(cx).floats_alone(panel));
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
    let current = current_saved_layout(cx);
    let locked = is_locked(cx);
    let (rows, has_project) = saved_layout_rows(cx);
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
                .enabled(!locked && !row.hidden);
            if has_project {
                item = item.icon(match row.tier {
                    Tier::Project => "project",
                    Tier::Mine => "mine",
                });
            }
            if row.hidden {
                item = item.detail(hidden_reason.clone());
            }
            item.into()
        })
        .collect();
    let preset = current.is_none().then(|| current_preset(cx)).flatten();
    [
        (VIEW_LAYOUT_EDITING, "automation-editing"),
        (VIEW_LAYOUT_TIMING, "options-timing"),
        (VIEW_LAYOUT_TRANSLATION, "main-window-translation"),
        (VIEW_LAYOUT_TYPESETTING, "automation-typesetting"),
        (VIEW_LAYOUT_KARAOKE, "audio-karaoke"),
    ]
    .into_iter()
    .map(|(id, label_ftl)| {
        let shown = LAYOUT_PRESET_COMMANDS
            .iter()
            .any(|(command, name)| *command == id && preset.as_deref() == Some(*name));
        MenuItem::literal(id, text(label_ftl, cx))
            .radio(shown)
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
    cx.try_global::<Panels>()
        .map(|p| p.i18n.read(cx).get(ftl).into_owned())
        .unwrap_or_default()
}

pub(super) fn lock_layout_row(label_ftl: &str, cx: &App) -> MenuItem {
    MenuItem::literal("GLOBAL_TOGGLE_LOCK_LAYOUT", text(label_ftl, cx))
        .closes_menu()
        .into()
}
