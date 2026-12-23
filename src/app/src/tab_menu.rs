use std::borrow::Cow;
use std::path::Path;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec, I18nHandle,
    KeymapHandle, LiteralMenuItem, MenuItem, TabId, ViewTabId, WorkspaceEntity, WorkspaceHandle,
    command_dialog_host, command_window, other_shell_windows,
};
use serde_json::{Value, json};

use crate::lifecycle::{Wording, after_review, review_tabs_then};

const SAVE_CMD: &str = "tabs.menu.save";
const SHOW_IN_FOLDER_CMD: &str = "tabs.menu.show_in_folder";
const COPY_PATH_CMD: &str = "tabs.menu.copy_path";
const SWITCH_CMD: &str = "tabs.menu.switch";
const MOVE_TO_WINDOW_CMD: &str = "tabs.menu.move_to_window";
const MOVE_TO_NEW_WINDOW: &str = "GLOBAL_MOVE_TAB_TO_NEW_WINDOW";
const CLOSE_CMD: &str = "tabs.menu.close";
const CLOSE_ALL_CMD: &str = "tabs.menu.close_all";

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn shortcut_for(command_id: &str, cx: &App) -> Option<String> {
    cx.try_global::<KeymapHandle>()
        .and_then(|h| h.0.read(cx).display_shortcut_for(command_id, None))
}

fn with_shortcut(item: LiteralMenuItem, global_command: &str, cx: &App) -> LiteralMenuItem {
    match shortcut_for(global_command, cx) {
        Some(keys) => item.shortcut(keys),
        None => item,
    }
}

fn workspace(cx: &App) -> Result<Entity<WorkspaceEntity>, CommandError> {
    cx.try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("no workspace".into()))
}

pub(crate) fn tab_json(tab: TabId) -> Value {
    match tab {
        TabId::Document(id) => json!({ "document": id.0 }),
        TabId::View(id) => json!({ "view": id.0 }),
    }
}

pub(crate) fn tab_from(value: &Value) -> Option<TabId> {
    let number = |key| value.get(key).and_then(Value::as_u64);
    number("document")
        .map(|id| DocumentId(id).into())
        .or_else(|| number("view").map(|id| ViewTabId(id).into()))
}

fn tab_arg(args: &Value) -> Result<TabId, CommandError> {
    tab_from(args)
        .ok_or_else(|| CommandError::InvalidArgs("missing numeric `document` or `view`".into()))
}

pub(crate) fn window_arg(args: &Value) -> Result<WindowId, CommandError> {
    args.get("window")
        .and_then(Value::as_u64)
        .and_then(|window| u32::try_from(window).ok())
        .map(WindowId)
        .ok_or_else(|| CommandError::InvalidArgs("missing numeric `window`".into()))
}

fn tabs_arg(args: &Value) -> Result<Vec<TabId>, CommandError> {
    args.get("tabs")
        .and_then(Value::as_array)
        .and_then(|tabs| tabs.iter().map(tab_from).collect())
        .ok_or_else(|| CommandError::InvalidArgs("missing array `tabs`".into()))
}

fn path_arg(args: &Value) -> Result<&str, CommandError> {
    args.get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| CommandError::InvalidArgs("missing non-empty `path`".into()))
}

/// Asks about the changes in `tabs`, then closes them all or none.
pub(crate) fn close_tabs(tabs: Vec<TabId>, wording: Wording, cx: &mut App) {
    after_review(
        move |cx| {
            let closing = tabs.clone();
            let listed = move |_: &App| tabs.clone();
            review_tabs_then(listed, wording, move |cx| close_now(closing, cx), cx);
        },
        cx,
    );
}

fn close_now(tabs: Vec<TabId>, cx: &mut App) {
    if let Ok(ws) = workspace(cx) {
        ws.update(cx, |ws, cx| {
            for tab in tabs {
                ws.close_tab(tab, cx);
            }
        });
    }
}

fn confirm_close_all(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let count = workspace(cx)?.read(cx).tabs().len();
    if count == 0 {
        return Ok(Value::Null);
    }
    let (message, detail) = {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let prompt = if count == 1 {
            i18n.get("tabs-close-the-tab").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", count as i64);
            i18n.format("tabs-close-all-tabs-6e2e37c9", &args)
        };
        (
            prompt,
            i18n.get("tabs-you-are-asked-about-unsaved").into_owned(),
        )
    };
    let spec = DialogSpec::new("closeAllTabs", "tabs-close-all-tabs-78c4326d")
        .message(message)
        .detail(detail)
        .buttons(vec![
            DialogButton {
                id: Cow::Borrowed("close"),
                label_ftl: Cow::Borrowed("tabs-close-all-tabs-78c4326d"),
                role: DialogButtonRole::Primary,
            },
            DialogButton {
                id: Cow::Borrowed("cancel"),
                label_ftl: Cow::Borrowed("tabs-cancel"),
                role: DialogButtonRole::Cancel,
            },
        ])
        .default_button("cancel")
        .on_close(|button, cx| {
            if button == Some("close") {
                let tabs = workspace(cx).map(|ws| ws.read(cx).tabs().to_vec());
                close_tabs(tabs.unwrap_or_default(), Wording::All, cx);
            }
        });
    let dialogs = command_dialog_host(window, cx)
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    dialogs.update(cx, |dialogs, cx| dialogs.open(spec, cx));
    Ok(Value::Null)
}

fn tab_title(ws: &WorkspaceEntity, tab: TabId, cx: &App) -> Option<String> {
    match tab {
        TabId::Document(id) => ws.tab_name(id, cx),
        TabId::View(id) => Some(ws.view_state(id)?.title.to_string()),
    }
}

/// A row per window other than the tab's own, named after its current tab. Choosing one moves the tab there.
pub(crate) fn other_window_rows(tab: TabId, cx: &App) -> Vec<MenuItem> {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>() else {
        return Vec::new();
    };
    let ws = workspace.0.read(cx);
    let own = ws.tab_window(tab).unwrap_or_else(|| ws.active_window());
    other_shell_windows(own, cx)
        .into_iter()
        .map(|window| {
            let title = ws
                .current_tab(window)
                .and_then(|current| tab_title(ws, current, cx))
                .unwrap_or_else(|| tr("home-home", cx));
            let mut args = tab_json(tab);
            args["window"] = json!(window.0);
            LiteralMenuItem::new(MOVE_TO_WINDOW_CMD, title)
                .args(args)
                .icon("window-restore")
                .into()
        })
        .collect()
}

fn move_to_window_submenu(tab: TabId, cx: &App) -> MenuItem {
    let submenu = MenuItem::submenu(
        "moveTabToWindowMenu",
        "tabs-move-tab-to-window",
        other_window_rows(tab, cx),
    )
    .submenu_icon("tab-to-window");
    match shortcut_for("GLOBAL_MOVE_TAB_TO_WINDOW", cx) {
        Some(keys) => submenu.submenu_detail(keys),
        None => submenu,
    }
}

/// Builds qt-final's `DocumentTabMenu` rows for a right-clicked tab or the empty tab strip of `window`.
/// "Switch to" puts the chosen tab in the place of `first_visible`, so it can be seen.
pub fn tab_menu_items(
    window: WindowId,
    tab: Option<TabId>,
    first_visible: Option<TabId>,
    cx: &mut App,
) -> Vec<MenuItem> {
    let comparison = tab
        .and_then(TabId::document)
        .map(|id| crate::comparison::comparison_submenu(id, first_visible, cx));
    let cx = &*cx;
    let (open_tabs, dirty, destination, switch_rows) = cx
        .try_global::<WorkspaceHandle>()
        .map(|handle| {
            let ws = handle.0.read(cx);
            let current = ws.current_tab(window);
            let tabs: Vec<TabId> = ws.tabs_in(window).collect();
            let dirty = match tab {
                Some(TabId::Document(id)) => ws.session(id, cx).is_some_and(|s| s.is_dirty()),
                Some(TabId::View(id)) => ws
                    .view_state(id)
                    .is_some_and(|state| state.commands.contains(&("GLOBAL_SAVE_SUBS", true))),
                None => false,
            };
            let destination = tab
                .and_then(TabId::document)
                .and_then(|id| ws.destination(id).map(|p| p.display().to_string()));
            let switch_rows = tabs
                .iter()
                .filter_map(|&open| {
                    let name = tab_title(ws, open, cx)?;
                    let mut args = tab_json(open);
                    args["first_visible"] = first_visible.map_or(Value::Null, tab_json);
                    Some(MenuItem::Literal(Box::new(
                        LiteralMenuItem::new(SWITCH_CMD, name)
                            .args(args)
                            .radio(current == Some(open)),
                    )))
                })
                .collect::<Vec<_>>();
            (tabs, dirty, destination, switch_rows)
        })
        .unwrap_or_default();

    let row = |command: &'static str, label_ftl: &str, icon: &'static str| {
        LiteralMenuItem::new(command, tr(label_ftl, cx)).icon(icon)
    };
    let switch_to = MenuItem::submenu("tabMenuSwitchTo", "tabs-switch-to", switch_rows)
        .submenu_icon("tab-switch");
    let save_all = MenuItem::Literal(Box::new(row(
        "GLOBAL_SAVE_ALL_SUBS",
        "tabs-save-all",
        "save-all",
    )));
    let close_all = MenuItem::Literal(Box::new(row(
        CLOSE_ALL_CMD,
        "tabs-close-all-tabs-78c4326d",
        "tab-close-all",
    )));

    let Some(id) = tab else {
        let new_tab = MenuItem::Literal(Box::new(with_shortcut(
            row("GLOBAL_ADD_PAGE", "tabs-new-tab", "tab-new"),
            "GLOBAL_ADD_PAGE",
            cx,
        )));
        return vec![new_tab, save_all, switch_to, MenuItem::Separator, close_all];
    };

    let to_json = |tabs: &[TabId]| -> Vec<Value> { tabs.iter().copied().map(tab_json).collect() };
    let others: Vec<TabId> = open_tabs
        .iter()
        .copied()
        .filter(|&open| open != id)
        .collect();
    let right = open_tabs
        .iter()
        .position(|&open| open == id)
        .map_or(&[][..], |index| &open_tabs[index + 1..]);

    let mut items = vec![
        MenuItem::Literal(Box::new(
            with_shortcut(row(SAVE_CMD, "tabs-save", "save"), "GLOBAL_SAVE_SUBS", cx)
                .args(tab_json(id))
                .enabled(dirty),
        )),
        save_all,
        MenuItem::Separator,
    ];
    if let Some(path) = destination {
        items.push(MenuItem::Literal(Box::new(
            row(SHOW_IN_FOLDER_CMD, "tabs-show-in-folder", "show-in-folder")
                .args(json!({ "path": &path })),
        )));
        items.push(MenuItem::Literal(Box::new(
            row(COPY_PATH_CMD, "tabs-copy-path", "copy-path").args(json!({ "path": &path })),
        )));
    }
    items.extend(comparison);
    items.extend([
        switch_to,
        MenuItem::Separator,
        MenuItem::Literal(Box::new(
            row(
                MOVE_TO_NEW_WINDOW,
                "tabs-move-tab-to-new-window",
                "tab-to-new-window",
            )
            .args(tab_json(id)),
        )),
        move_to_window_submenu(id, cx),
        MenuItem::Separator,
        MenuItem::Literal(Box::new(
            with_shortcut(
                row(CLOSE_CMD, "tabs-close-6ebab523", "tab-close"),
                "GLOBAL_CLOSE_PAGE",
                cx,
            )
            .args(json!({ "tabs": to_json(&[id]) })),
        )),
        MenuItem::Literal(Box::new(
            row(CLOSE_CMD, "tabs-close-other-tabs", "tab-close-others")
                .args(json!({ "tabs": to_json(&others) }))
                .enabled(!others.is_empty()),
        )),
        MenuItem::Literal(Box::new(
            row(CLOSE_CMD, "tabs-close-tabs-to-the-right", "tab-close-right")
                .args(json!({ "tabs": to_json(right) }))
                .enabled(!right.is_empty()),
        )),
        close_all,
    ]);
    items
}

/// Registers the `tabs.menu.*` commands used by [`tab_menu_items`].
pub fn register_tab_menu_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(SAVE_CMD, |args, window, cx| {
            let tab = tab_arg(args)?;
            let ws = workspace(cx)?;
            ws.update(cx, |ws, cx| ws.select_tab(tab, cx));
            CommandRegistry::dispatch_global("GLOBAL_SAVE_SUBS", &Value::Null, window, cx)
        });
        reg.register_handler(SHOW_IN_FOLDER_CMD, |args, _, cx| {
            let path = path_arg(args)?;
            cx.reveal_path(Path::new(path));
            Ok(Value::Null)
        });
        reg.register_handler(COPY_PATH_CMD, |args, _, cx| {
            let path = path_arg(args)?;
            cx.write_to_clipboard(ClipboardItem::new_string(path.to_owned()));
            Ok(Value::Null)
        });
        reg.register_handler(SWITCH_CMD, |args, _, cx| {
            let tab = tab_arg(args)?;
            let ws = workspace(cx)?;
            ws.update(cx, |ws, cx| {
                if let Some(first) = tab_from(&args["first_visible"]) {
                    ws.swap_tabs(tab, first, cx);
                }
                ws.select_tab(tab, cx);
            });
            Ok(Value::Null)
        });
        reg.register_handler(MOVE_TO_WINDOW_CMD, |args, _, cx| {
            let tab = tab_arg(args)?;
            let window = window_arg(args)?;
            crate::tab_moves::move_tab(tab, window, usize::MAX, cx);
            Ok(Value::Null)
        });
        reg.register_handler(MOVE_TO_NEW_WINDOW, |args, window, cx| {
            let chosen = tab_from(args).or_else(|| {
                let shell = command_window(window.as_deref(), cx)?;
                workspace(cx).ok()?.read(cx).current_tab(shell)
            });
            if let Some(tab) = chosen {
                crate::tab_moves::move_to_new_window(tab, None, cx).detach();
            }
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_CMD, |args, _, cx| {
            close_tabs(tabs_arg(args)?, Wording::Tab, cx);
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_ALL_CMD, |_, window, cx| {
            confirm_close_all(window.as_deref(), cx)
        });
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{
        AppContext as _, Context, Empty, FocusHandle, Focusable, IntoElement, Render, SharedString,
        TestAppContext,
    };
    use hikari_shell::{
        DialogHost, I18nEntity, LogNoticeRequest, LogPost, LogSeverity, OpenProject,
        ProjectsHandle, TabView, ViewTabState, document_project, install_shell_globals,
        open_view_tab, register_shell_window, set_app_log_sink,
    };

    use super::*;

    struct Merge(FocusHandle);

    impl Render for Merge {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    impl Focusable for Merge {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    impl TabView for Merge {
        fn tab_key(&self) -> SharedString {
            "merge".into()
        }

        fn tab_state(&self, _: &App) -> ViewTabState {
            ViewTabState {
                title: "Merge".into(),
                ..Default::default()
            }
        }
    }

    fn window_rows(tab: impl Into<TabId>, cx: &App) -> Vec<LiteralMenuItem> {
        other_window_rows(tab.into(), cx)
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Literal(row) => Some(*row),
                _ => None,
            })
            .collect()
    }

    #[gpui::test]
    fn close_all_asks_in_the_window_the_command_came_from(cx: &mut TestAppContext) {
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            workspace.update(cx, |ws, cx| ws.create_new(cx));
            cx.set_global(WorkspaceHandle(workspace));
            register_tab_menu_commands(cx);
            i18n
        });
        let windows = [(); 2].map(|_| {
            cx.add_window(|window, cx| {
                register_shell_window(window, cx);
                let mut host = DialogHost::new(i18n.clone());
                host.bind_window(window.window_handle().window_id());
                host
            })
        });
        cx.run_until_parked();
        for (at, asked) in [(0, [1, 0]), (1, [1, 1])] {
            cx.update_window(windows[at].into(), |_, window, cx| {
                CommandRegistry::dispatch_global(CLOSE_ALL_CMD, &Value::Null, Some(window), cx)
            })
            .expect("open")
            .expect("runs");
            let depths = windows.map(|w| w.read_with(cx, |host, _| host.depth()).expect("open"));
            assert_eq!(depths, asked);
        }
    }

    #[gpui::test]
    fn a_tab_moves_to_any_other_open_window_and_joins_its_project(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            register_tab_menu_commands(cx);
            crate::projects::install(None, cx);
            workspace
        });
        let notices = Rc::new(RefCell::new(Vec::new()));
        let log = notices.clone();
        cx.update(|cx| set_app_log_sink(cx, move |post, _| log.borrow_mut().push(post)));
        let open_window = |cx: &mut TestAppContext| {
            let window = cx.add_window(|_, _| Empty);
            let id = window
                .update(cx, |_, window, cx| register_shell_window(window, cx))
                .expect("open");
            (window, id)
        };
        let (_, first) = open_window(cx);
        let [document, _] =
            [(); 2].map(|_| workspace.update(cx, |ws, cx| ws.create_new_in(first, cx)));
        assert!(cx.update(|cx| window_rows(document, cx)).is_empty());

        let (second_window, _) = open_window(cx);
        let (_, third) = open_window(cx);
        let shown = workspace.update(cx, |ws, cx| ws.create_new_in(third, cx));
        cx.update(|cx| {
            let project = OpenProject {
                root: "/show".into(),
                name: "Show".to_owned(),
                trusted: false,
            };
            let projects = cx.global::<ProjectsHandle>().0.clone();
            projects.update(cx, |p, cx| p.set_project(third, Some(project), cx));
        });
        let project_of = |id, cx: &mut TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| document_project(id, cx).map(|p| p.name))
        };
        assert_eq!(project_of(document, cx), None);
        cx.update(|cx| {
            let labels: Vec<_> = window_rows(document, cx)
                .iter()
                .map(|row| row.label.to_string())
                .collect();
            let tab = workspace.read(cx).tab_name(shown, cx).expect("open");
            assert_eq!(labels, ["Home".to_owned(), tab]);
        });

        let rows = cx.update(|cx| window_rows(document, cx));
        let choose = |row: &LiteralMenuItem, cx: &mut TestAppContext| {
            cx.update(|cx| CommandRegistry::dispatch_global(&row.command_id, &row.args, None, cx))
                .expect("runs");
            workspace.read_with(cx, |ws, _| ws.window_of(document))
        };
        assert_eq!(choose(&rows[1], cx), Some(third));
        assert_eq!(project_of(document, cx).as_deref(), Some("Show"));
        let text = "This tab now uses the project Show.";
        let joined = LogNoticeRequest::new(LogSeverity::Info, text, "").window(third);
        assert_eq!(*notices.borrow(), [LogPost::Notice(joined)]);

        second_window
            .update(cx, |_, window, _| window.remove_window())
            .expect("open");
        cx.run_until_parked();
        assert_eq!(choose(&rows[0], cx), Some(third));

        workspace.update(cx, |ws, cx| ws.move_document(document, first, cx));
        assert_eq!(project_of(document, cx), None);
        assert_eq!(notices.borrow().len(), 1);

        let merge = cx.update(|cx| {
            let view = cx.new(|cx| Merge(cx.focus_handle()));
            open_view_tab(view, first, cx).expect("a workspace")
        });
        let rows = cx.update(|cx| window_rows(merge, cx));
        assert_eq!(rows.len(), 1);
        choose(&rows[0], cx);
        cx.update(|cx| {
            assert_eq!(workspace.read(cx).tab_window(merge.into()), Some(third));
            assert_eq!(window_rows(document, cx)[0].label, "Merge");
            let compares = |item: &MenuItem| matches!(item, MenuItem::Submenu { id, .. } if *id == "subtitleComparisonMenu");
            assert!(!tab_menu_items(third, Some(merge.into()), None, cx).iter().any(compares));
        });
    }
}
