use std::collections::{BTreeSet, HashMap};

use gpui::{App, BorrowAppContext as _, Entity};
use hikari_dock::{DockPanelMeta, PanelCatalog};
use hikari_i18n::FluentArgs;
use hikari_plugins_ui::{on_plugins_changed, plugin_panels};
use hikari_shell::menu_ids::{panel_close_command, panel_float_command, panel_show_command};
use hikari_shell::{CommandRegistry, I18nEntity, MenuItem, register_submenu_additions};

use super::commands::register_panel_commands;
use super::view_menu::panel_rows;
use super::{dock, i18n, windows};

pub(super) fn register(cx: &mut App) {
    register_submenu_additions(cx, "view-panels", panel_submenus);
    sync_commands(cx);
    if let Some(watch) = on_plugins_changed(cx, sync_commands) {
        watch.detach();
    }
}

fn is_plugin_panel_command(id: &str) -> bool {
    id.starts_with("VIEW_PANEL_SHOW:plugin:")
        || id.starts_with("VIEW_PANEL_FLOAT:plugin:")
        || id.starts_with("VIEW_PANEL_CLOSE:plugin:")
}

pub(super) fn sync_commands(cx: &mut App) {
    let panels = plugin_panels(cx);
    if cx.has_global::<CommandRegistry>() {
        let active: BTreeSet<String> = panels
            .iter()
            .flat_map(|panel| {
                [
                    panel_show_command(&panel.dock_id),
                    panel_float_command(&panel.dock_id),
                    panel_close_command(&panel.dock_id),
                ]
            })
            .collect();
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            let stale: Vec<String> = reg
                .command_ids()
                .iter()
                .filter(|id| is_plugin_panel_command(id) && !active.contains(*id))
                .cloned()
                .collect();
            for id in stale {
                reg.unregister(&id);
            }
            for panel in &panels {
                register_panel_commands(reg, &panel.dock_id);
            }
        });
    }
    if let Some(i18n) = i18n(cx) {
        for shell in windows(cx) {
            if let Some(dock) = dock(shell, cx) {
                name_in(dock.read(cx).catalog(), &i18n, cx);
            }
        }
    }
}

/// Gives the plugin panels in `catalog` their titles, and tooltips that name their plugins.
pub(super) fn name_in(catalog: &PanelCatalog, i18n: &Entity<I18nEntity>, cx: &App) {
    for panel in plugin_panels(cx) {
        let mut args = FluentArgs::new();
        args.set("arg1", panel.title.as_str());
        args.set("arg2", panel.plugin_name.as_str());
        let tip = i18n.read(cx).runtime().format("plugins-from", &args);
        catalog.set_title(&panel.dock_id, panel.title.into());
        catalog.set_tip(&panel.dock_id, Some(tip.into()));
    }
}

pub(super) fn apply_meta(metas: &mut [DockPanelMeta], cx: &App) {
    let plugins: HashMap<String, _> = plugin_panels(cx)
        .into_iter()
        .map(|panel| (panel.dock_id.clone(), panel))
        .collect();
    for meta in metas {
        if let Some(panel) = plugins.get(&meta.name) {
            meta.title = panel.title.clone().into();
            meta.icon = Some(panel.icon.clone().into());
        }
    }
}

fn panel_submenus(cx: &mut App) -> Vec<MenuItem> {
    plugin_panels(cx)
        .into_iter()
        .filter(|panel| panel.is_shown)
        .map(|panel| {
            MenuItem::submenu(
                format!("view-panels-{}", panel.dock_id),
                panel.title.replace('&', "&&"),
                panel_rows(&panel.dock_id, cx),
            )
            .submenu_icon(panel.icon)
            .submenu_detail(panel.plugin_name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use gpui::AppContext as _;
    use hikari_os_hooks::OsSandbox;
    use hikari_plugins_ui::{
        PluginRuntimeGlobal, on_plugins_changed, plugin_installer, register_plugins_wiring,
        set_plugin_enabled,
    };
    use hikari_settings::WindowId;
    use hikari_shell::menu_ids::{panel_close_command, panel_float_command, panel_show_command};
    use hikari_shell::{CommandRegistry, PanelRegistrationStore};
    use hikari_test_support::{run_headless_no_gpu, viewport};

    use crate::automation_plugins::sync_plugin_panels;
    use crate::panels::{dock, registered, show_panel};
    use crate::{ShellWindow, build_service_registry, install_standard_globals};

    #[test]
    fn disabling_plugin_unregisters_and_closes_open_panels_and_reenabling_restores_them() {
        let root =
            std::env::temp_dir().join(format!("hikari-plugin-panel-reload-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let plugin_dir = root.join("dev-plugin");
        let user_dir = root.join("user");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(plugin_dir.join("plugin.wasm"), b"").unwrap();
        fs::write(
            plugin_dir.join("hikari-plugin.json"),
            r#"{
                "id": "org.example.panel-reload",
                "name": "Panel Reload",
                "version": "1.0.0",
                "api": 1,
                "wasm": "plugin.wasm",
                "authors": ["Ana"],
                "contributes": {
                    "panels": [
                        { "id": "side", "title": "Side Tool", "area": "right" },
                        { "id": "bottom", "title": "Bottom Tool", "area": "bottom" }
                    ]
                }
            }"#,
        )
        .unwrap();

        let plugin_id = "org.example.panel-reload";
        let side_dock = format!("plugin:{plugin_id}/side");
        let bottom_dock = format!("plugin:{plugin_id}/bottom");
        let plugin_dir_for_test = plugin_dir.clone();
        let user_dir_for_test = user_dir.clone();

        run_headless_no_gpu(move |session| async move {
            session.update(|cx| {
                let rt = PluginRuntimeGlobal::with_sandbox(
                    Some(user_dir_for_test),
                    Some(Arc::new(OsSandbox)),
                );
                let services = build_service_registry(&rt, None);
                install_standard_globals(cx, None, services, rt);
                let installer = plugin_installer(cx).unwrap();
                let review = installer.review_dev(&plugin_dir_for_test).unwrap();
                installer
                    .install_dev(&review, &plugin_dir_for_test)
                    .unwrap();
                register_plugins_wiring(Arc::new(|_, _| ()), Arc::new(|_, _, _| ()), cx);
                sync_plugin_panels(cx);
                if let Some(watch) = on_plugins_changed(cx, sync_plugin_panels) {
                    watch.detach();
                }
            });

            let main = session
                .open_window(viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;

            session.update_window(main, |_, window, cx| {
                let dock = dock(WindowId(0), cx).expect("shell window dock");
                show_panel(&dock, &side_dock, window, cx);
                show_panel(&dock, &bottom_dock, window, cx);
            })?;
            session.draw_window(main)?;

            let panel_state = |dock_id: &str| {
                let dock_id = dock_id.to_owned();
                session.update(|cx| {
                    let dock = dock(WindowId(0), cx).expect("shell window dock");
                    let dock = dock.read(cx);
                    let reg = cx.global::<CommandRegistry>();
                    (
                        registered(&dock_id, cx),
                        dock.is_panel_shown(&dock_id, cx),
                        dock.sidebars().contains_panel(&dock_id).is_some(),
                        dock.catalog().contains(&dock_id),
                        reg.has_handler(&panel_show_command(&dock_id)),
                        reg.has_handler(&panel_float_command(&dock_id)),
                        reg.has_handler(&panel_close_command(&dock_id)),
                    )
                })
            };

            assert_eq!(
                panel_state(&side_dock),
                (true, true, true, true, true, true, true),
                "sidebar plugin panel is registered and shown while enabled"
            );
            assert_eq!(
                panel_state(&bottom_dock),
                (true, true, false, true, true, true, true),
                "docked plugin panel is registered and shown while enabled"
            );

            session.update(|cx| {
                set_plugin_enabled(plugin_id, false, cx).unwrap();
            });
            for _ in 0..10 {
                session.update(|cx| cx.spawn(async |_| {})).await;
            }
            session.draw_window(main)?;

            assert_eq!(
                panel_state(&side_dock),
                (false, false, false, false, false, false, false),
                "disabling removes sidebar plugin panel from store, sidebar, catalog, and commands"
            );
            assert_eq!(
                panel_state(&bottom_dock),
                (false, false, false, false, false, false, false),
                "disabling removes docked plugin panel from store, dock, catalog, and commands"
            );
            assert!(session.update(|cx| {
                !cx.global::<PanelRegistrationStore>()
                    .list()
                    .iter()
                    .any(|p| p.name.as_ref() == side_dock || p.name.as_ref() == bottom_dock)
            }));

            session.update(|cx| {
                set_plugin_enabled(plugin_id, true, cx).unwrap();
            });
            session.draw_window(main)?;

            assert_eq!(
                panel_state(&side_dock),
                (true, false, false, false, true, true, true),
                "re-enabling restores registration and panel commands cleanly"
            );
            session.update_window(main, |_, window, cx| {
                let dock = dock(WindowId(0), cx).expect("shell window dock");
                show_panel(&dock, &side_dock, window, cx);
            })?;
            session.draw_window(main)?;

            let title = session.update(|cx| {
                let dock = dock(WindowId(0), cx).expect("shell window dock");
                dock.read(cx)
                    .catalog()
                    .get(&side_dock)
                    .map(|entry| entry.title().to_string())
            });
            assert_eq!(title.as_deref(), Some("Side Tool"));
            assert_eq!(
                panel_state(&side_dock),
                (true, true, true, true, true, true, true),
                "re-enabled plugin panel opens again without restart"
            );
            Ok(())
        })
        .expect("plugin panel disable/re-enable lifecycle in headless shell");

        let _ = fs::remove_dir_all(&root);
    }
}
