use std::path::Path;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, I18nHandle, KeymapHandle, LiteralMenuItem,
    LogSeverity, MenuItem, TabId, ViewTabId, WorkspaceEntity, WorkspaceHandle, command_window,
    log_notice, other_shell_windows, with_i18n,
};
use hikari_workspace::OpenEntryPoint;
use serde_json::{Value, json};

use crate::background_open::{OpenTarget, open_subtitles};
use crate::lifecycle::{Wording, after_review, review_tabs_then};

const SAVE_CMD: &str = "tabs.menu.save";
const SHOW_IN_FOLDER_CMD: &str = "tabs.menu.show_in_folder";
const COPY_PATH_CMD: &str = "tabs.menu.copy_path";
const SWITCH_CMD: &str = "tabs.menu.switch";
const MOVE_TO_WINDOW_CMD: &str = "tabs.menu.move_to_window";
const MOVE_TO_NEW_WINDOW: &str = "GLOBAL_MOVE_TAB_TO_NEW_WINDOW";
const REOPEN_CLOSED: &str = "GLOBAL_REOPEN_CLOSED_TAB";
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

fn close_all_in(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let shell = command_window(window, cx)
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    let tabs: Vec<TabId> = workspace(cx)?.read(cx).tabs_in(shell).collect();
    if !tabs.is_empty() {
        close_tabs(tabs, Wording::All, cx);
    }
    Ok(Value::Null)
}

fn can_reopen_in(window: WindowId, cx: &App) -> bool {
    workspace(cx).is_ok_and(|ws| ws.read(cx).has_closed_tab(window))
}

fn reopen_closed_tab(window: Option<&Window>, cx: &mut App) -> Result<Value, CommandError> {
    let shell = command_window(window, cx)
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    let Some(closed) = workspace(cx)?.update(cx, |ws, _| ws.take_closed_tab(shell)) else {
        return Ok(Value::Null);
    };
    if !closed.path.is_file() {
        let name = closed.path.file_name().unwrap_or(closed.path.as_os_str());
        let mut args = FluentArgs::new();
        args.set("name", name.to_string_lossy());
        let title = tr("tabs-reopen-closed-tab", cx);
        let text = with_i18n(cx, |i18n| i18n.format("tabs-closed-file-is-gone", &args));
        log_notice(cx, LogSeverity::Warning, title, text);
        return Ok(Value::Null);
    }
    let target = OpenTarget {
        window: Some(shell),
        row: closed.active_row.and_then(|row| row.try_into().ok()),
        tab_index: Some(closed.index),
        ..OpenTarget::default()
    };
    let path = json!({ "path": &closed.path });
    open_subtitles(vec![closed.path], OpenEntryPoint::FileOpen, target, cx);
    Ok(path)
}

fn tab_title(ws: &WorkspaceEntity, tab: TabId, cx: &App) -> Option<String> {
    match tab {
        TabId::Document(id) => ws.tab_name(id, cx),
        TabId::View(id) => Some(ws.view_state(id)?.title.to_string()),
    }
}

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

    let reopen = MenuItem::Literal(Box::new(
        with_shortcut(
            row(REOPEN_CLOSED, "tabs-reopen-closed-tab", "last-session"),
            REOPEN_CLOSED,
            cx,
        )
        .enabled(can_reopen_in(window, cx)),
    ));

    let Some(id) = tab else {
        let new_tab = MenuItem::Literal(Box::new(with_shortcut(
            row("GLOBAL_ADD_PAGE", "tabs-new-tab", "tab-new"),
            "GLOBAL_ADD_PAGE",
            cx,
        )));
        return vec![
            new_tab,
            save_all,
            switch_to,
            MenuItem::Separator,
            close_all,
            reopen,
        ];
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
        reopen,
    ]);
    items
}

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
            close_all_in(window.as_deref(), cx)
        });
        reg.register_handler(REOPEN_CLOSED, |_, window, cx| {
            reopen_closed_tab(window.as_deref(), cx)
        });
        reg.set_availability(REOPEN_CLOSED, |cx| {
            let window = workspace(cx).map(|ws| ws.read(cx).active_window());
            if window.is_ok_and(|window| can_reopen_in(window, cx)) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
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
        I18nEntity, LogNoticeRequest, LogPost, LogSeverity, OpenProject, ProjectsHandle, TabView,
        ViewTabState, document_project, install_shell_globals, open_view_tab,
        register_shell_window, set_app_log_sink,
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
    fn closed_tabs_reopen_newest_first_at_their_place_and_line(cx: &mut TestAppContext) {
        use crate::background_open::tests::{TempDir, load_in_background, wait_for_files};

        let dir = TempDir::new("reopen");
        let paths = ["a.ass", "b.ass", "c.ass", "gone.ass"].map(|name| dir.path().join(name));
        let text = "[Events]\nFormat: Start, End, Text\n\
                    Dialogue: 0:00:01.00,0:00:02.00,One\n\
                    Dialogue: 0:00:02.00,0:00:03.00,Two\n";
        for path in &paths {
            std::fs::write(path, text).unwrap();
        }
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            load_in_background(1, cx);
            register_tab_menu_commands(cx);
            workspace
        });
        let window = cx.add_window(|_, _| Empty);
        let shell = window
            .update(cx, |_, window, cx| register_shell_window(window, cx))
            .unwrap();
        cx.update(|cx| {
            let target = OpenTarget {
                window: Some(shell),
                ..OpenTarget::default()
            };
            open_subtitles(paths.to_vec(), OpenEntryPoint::FileOpen, target, cx);
        });
        wait_for_files(cx);
        let open = |cx: &mut TestAppContext| {
            workspace.read_with(cx, |ws, _| {
                let files = ws.documents_in(shell).filter_map(|id| ws.destination(id));
                files.map(Path::to_path_buf).collect::<Vec<_>>()
            })
        };
        let reopen = |cx: &mut TestAppContext| {
            window
                .update(cx, |_, window, cx| {
                    let args = Value::Null;
                    CommandRegistry::dispatch_global(REOPEN_CLOSED, &args, Some(window), cx)
                })
                .unwrap()
                .unwrap();
            wait_for_files(cx);
        };
        assert_eq!(open(cx), paths);

        workspace.update(cx, |ws, cx| {
            let [_, b, c, gone] = ws.open_documents()[..] else {
                panic!("four tabs");
            };
            let session = ws.session_entity(b).unwrap();
            session.update(cx, |session, cx| {
                let second = session.document().lines().nth(1).unwrap().id;
                session.set_selection(hikari_document::Selection::single(second), cx);
            });
            for id in [b, c, gone] {
                ws.close(id, cx);
            }
        });
        std::fs::remove_file(&paths[3]).unwrap();

        reopen(cx);
        assert_eq!(open(cx), paths[..1], "a missing file only leaves the list");
        reopen(cx);
        reopen(cx);
        assert_eq!(open(cx), paths[..3]);
        workspace.read_with(cx, |ws, cx| {
            let b = ws.open_documents()[1];
            assert_eq!(ws.active_document(), Some(b));
            assert_eq!(ws.active_row(b, cx), Some(1));
            assert!(!ws.has_closed_tab(shell));
        });
    }

    #[gpui::test]
    fn close_all_closes_only_the_tabs_of_the_window_it_came_from(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            register_tab_menu_commands(cx);
            workspace
        });
        let windows = [(); 2].map(|_| {
            let window = cx.add_window(|_, _| Empty);
            let shell = window
                .update(cx, |_, window, cx| register_shell_window(window, cx))
                .expect("open");
            workspace.update(cx, |ws, cx| {
                ws.create_new_in(shell, cx);
                ws.create_new_in(shell, cx);
            });
            (window, shell)
        });
        let (second, _) = windows[1];
        cx.update_window(second.into(), |_, window, cx| {
            CommandRegistry::dispatch_global(CLOSE_ALL_CMD, &Value::Null, Some(window), cx)
        })
        .expect("open")
        .expect("runs");
        cx.run_until_parked();
        let left =
            windows.map(|(_, shell)| workspace.read_with(cx, |ws, _| ws.tabs_in(shell).count()));
        assert_eq!(left, [2, 0]);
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

        workspace.update(cx, |ws, cx| ws.move_tab(document, first, usize::MAX, cx));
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
