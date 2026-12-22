use std::borrow::Cow;
use std::path::Path;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity, Global, Window};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec, I18nHandle,
    KeymapHandle, LiteralMenuItem, MenuItem, WorkspaceEntity, WorkspaceHandle,
    is_shell_window_open, other_shell_windows,
};
use serde_json::{Value, json};

const SAVE_CMD: &str = "tabs.menu.save";
const SHOW_IN_FOLDER_CMD: &str = "tabs.menu.show_in_folder";
const COPY_PATH_CMD: &str = "tabs.menu.copy_path";
const SWITCH_CMD: &str = "tabs.menu.switch";
const MOVE_TO_WINDOW_CMD: &str = "tabs.menu.move_to_window";
const CLOSE_CMD: &str = "tabs.menu.close";
const CLOSE_REVIEWED_CMD: &str = "tabs.menu.close_reviewed";
const CLOSE_ALL_CMD: &str = "tabs.menu.close_all";

#[derive(Default)]
struct PendingTabClose(Vec<DocumentId>);

impl Global for PendingTabClose {}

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

fn document_arg(args: &Value) -> Result<DocumentId, CommandError> {
    args.get("document")
        .and_then(Value::as_u64)
        .map(DocumentId)
        .ok_or_else(|| CommandError::InvalidArgs("missing numeric `document`".into()))
}

fn window_arg(args: &Value) -> Result<WindowId, CommandError> {
    args.get("window")
        .and_then(Value::as_u64)
        .and_then(|window| u32::try_from(window).ok())
        .map(WindowId)
        .ok_or_else(|| CommandError::InvalidArgs("missing numeric `window`".into()))
}

fn documents_arg(args: &Value) -> Result<Vec<DocumentId>, CommandError> {
    let array = args
        .get("documents")
        .and_then(Value::as_array)
        .ok_or_else(|| CommandError::InvalidArgs("missing array `documents`".into()))?;
    let mut ids = Vec::with_capacity(array.len());
    for value in array {
        let raw = value
            .as_u64()
            .ok_or_else(|| CommandError::InvalidArgs("document id must be an integer".into()))?;
        ids.push(DocumentId(raw));
    }
    Ok(ids)
}

fn path_arg(args: &Value) -> Result<&str, CommandError> {
    args.get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| CommandError::InvalidArgs("missing non-empty `path`".into()))
}

fn start_tab_close(
    documents: Vec<DocumentId>,
    kind: &str,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let raw_ids: Vec<u64> = documents.iter().map(|id| id.0).collect();
    cx.set_global(PendingTabClose(documents));
    CommandRegistry::dispatch_global(
        "documents.review_close",
        &json!({
            "documents": raw_ids,
            "kind": kind,
            "then": CLOSE_REVIEWED_CMD,
        }),
        window,
        cx,
    )
}

/// The tab's own close button and middle click.
pub fn close_tab(id: DocumentId, cx: &mut App) {
    if let Err(err) = start_tab_close(vec![id], "tab", None, cx) {
        eprintln!("{CLOSE_CMD}: {err}");
    }
}

fn confirm_close_all(cx: &mut App) -> Result<Value, CommandError> {
    let count = workspace(cx)?.read(cx).open_documents().len();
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
                let ids: Vec<u64> = cx
                    .try_global::<WorkspaceHandle>()
                    .map(|ws| {
                        ws.0.read(cx)
                            .open_documents()
                            .iter()
                            .map(|id| id.0)
                            .collect()
                    })
                    .unwrap_or_default();
                if !ids.is_empty()
                    && let Err(err) = CommandRegistry::dispatch_global(
                        CLOSE_CMD,
                        &json!({ "documents": ids, "kind": "all" }),
                        None,
                        cx,
                    )
                {
                    eprintln!("{CLOSE_CMD}: {err}");
                }
            }
        });
    let dialogs = crate::chrome::dialog_host(cx)
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    dialogs.update(cx, |dialogs, cx| dialogs.open(spec, cx));
    Ok(Value::Null)
}

/// qt-final `MoveTabMenu`: a row per other window, named after its current tab.
fn move_to_window_submenu(document: DocumentId, cx: &App) -> MenuItem {
    let rows = cx.try_global::<WorkspaceHandle>().map(|handle| {
        let ws = handle.0.read(cx);
        let own = ws.window_of(document).unwrap_or_else(|| ws.active_window());
        other_shell_windows(own, cx)
            .into_iter()
            .map(|window| {
                let title = ws
                    .active_in(window)
                    .and_then(|current| ws.tab_name(current, cx))
                    .unwrap_or_else(|| tr("home-home", cx));
                LiteralMenuItem::new(MOVE_TO_WINDOW_CMD, title)
                    .args(json!({ "document": document.0, "window": window.0 }))
                    .icon("window-restore")
                    .into()
            })
            .collect()
    });
    MenuItem::submenu(
        "moveTabToWindowMenu",
        "tabs-move-tab-to-window",
        rows.unwrap_or_default(),
    )
    .submenu_icon("tab-to-window")
}

/// Builds qt-final's `DocumentTabMenu` rows for a right-clicked tab or the empty tab strip.
/// "Switch to" puts the chosen tab in the place of `first_visible`, so it can be seen.
pub fn tab_menu_items(
    tab: Option<DocumentId>,
    first_visible: Option<DocumentId>,
    cx: &mut App,
) -> Vec<MenuItem> {
    let comparison = tab.map(|id| crate::comparison::comparison_submenu(id, first_visible, cx));
    let cx = &*cx;
    let (open_docs, dirty, destination, switch_rows) = cx
        .try_global::<WorkspaceHandle>()
        .map(|handle| {
            let ws = handle.0.read(cx);
            let open_docs = ws.open_documents().to_vec();
            let active = ws.active_document();
            let dirty = tab.is_some_and(|id| ws.session(id, cx).is_some_and(|s| s.is_dirty()));
            let destination =
                tab.and_then(|id| ws.destination(id).map(|p| p.display().to_string()));
            let switch_rows = open_docs
                .iter()
                .filter_map(|&doc_id| {
                    let name = ws.tab_name(doc_id, cx)?;
                    Some(MenuItem::Literal(Box::new(
                        LiteralMenuItem::new(SWITCH_CMD, name)
                            .args(json!({
                                "document": doc_id.0,
                                "first_visible": first_visible.map(|first| first.0),
                            }))
                            .radio(active == Some(doc_id)),
                    )))
                })
                .collect::<Vec<_>>();
            (open_docs, dirty, destination, switch_rows)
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

    let others: Vec<u64> = open_docs
        .iter()
        .copied()
        .filter(|&doc_id| doc_id != id)
        .map(|doc_id| doc_id.0)
        .collect();
    let right: Vec<u64> = open_docs
        .iter()
        .position(|&doc_id| doc_id == id)
        .map(|index| {
            open_docs[index + 1..]
                .iter()
                .map(|doc_id| doc_id.0)
                .collect()
        })
        .unwrap_or_default();
    let has_right = !right.is_empty();

    let mut items = vec![
        MenuItem::Literal(Box::new(
            with_shortcut(row(SAVE_CMD, "tabs-save", "save"), "GLOBAL_SAVE_SUBS", cx)
                .args(json!({ "document": id.0 }))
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
                "GLOBAL_MOVE_TAB_TO_NEW_WINDOW",
                "tabs-move-tab-to-new-window",
                "tab-to-new-window",
            )
            .args(json!({ "document": id.0 })),
        )),
        move_to_window_submenu(id, cx),
        MenuItem::Separator,
        MenuItem::Literal(Box::new(
            with_shortcut(
                row(CLOSE_CMD, "tabs-close-6ebab523", "tab-close"),
                "GLOBAL_CLOSE_PAGE",
                cx,
            )
            .args(json!({ "documents": [id.0] })),
        )),
        MenuItem::Literal(Box::new(
            row(CLOSE_CMD, "tabs-close-other-tabs", "tab-close-others")
                .args(json!({ "documents": others }))
                .enabled(open_docs.len() > 1),
        )),
        MenuItem::Literal(Box::new(
            row(CLOSE_CMD, "tabs-close-tabs-to-the-right", "tab-close-right")
                .args(json!({ "documents": right }))
                .enabled(has_right),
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
            let id = document_arg(args)?;
            let ws = workspace(cx)?;
            ws.update(cx, |ws, cx| ws.set_active(id, cx));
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
            let id = document_arg(args)?;
            let first_visible = args.get("first_visible").and_then(Value::as_u64);
            let ws = workspace(cx)?;
            ws.update(cx, |ws, cx| {
                if let Some(first) = first_visible {
                    ws.swap_tabs(id, DocumentId(first), cx);
                }
                ws.set_active(id, cx);
            });
            Ok(Value::Null)
        });
        reg.register_handler(MOVE_TO_WINDOW_CMD, |args, _, cx| {
            let id = document_arg(args)?;
            let window = window_arg(args)?;
            if is_shell_window_open(window, cx) {
                workspace(cx)?.update(cx, |ws, cx| ws.move_document(id, window, cx));
            }
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_CMD, |args, window, cx| {
            let documents = documents_arg(args)?;
            let kind = args.get("kind").and_then(Value::as_str).unwrap_or("tab");
            start_tab_close(documents, kind, window, cx)
        });
        reg.register_handler(CLOSE_REVIEWED_CMD, |_, _, cx| {
            let pending = std::mem::take(&mut cx.default_global::<PendingTabClose>().0);
            let ws = workspace(cx)?;
            ws.update(cx, |ws, cx| {
                for id in pending {
                    ws.close(id, cx);
                }
            });
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_ALL_CMD, |_, _, cx| confirm_close_all(cx));
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{AppContext as _, Empty, TestAppContext};
    use hikari_shell::{
        I18nEntity, LogNoticeRequest, LogPost, LogSeverity, OpenProject, ProjectsHandle,
        document_project, install_shell_globals, register_shell_window, set_app_log_sink,
    };

    use super::*;

    fn window_rows(document: DocumentId, cx: &App) -> Vec<LiteralMenuItem> {
        let MenuItem::Submenu { items, .. } = move_to_window_submenu(document, cx) else {
            unreachable!("a submenu row")
        };
        items
            .into_iter()
            .filter_map(|item| match item {
                MenuItem::Literal(row) => Some(*row),
                _ => None,
            })
            .collect()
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
            crate::projects::install(None, None, cx);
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
        let document = workspace.update(cx, |ws, cx| ws.create_new_in(first, cx));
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
    }
}
