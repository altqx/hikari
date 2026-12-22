use std::borrow::Cow;
use std::path::Path;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec, I18nHandle,
    KeymapHandle, LiteralMenuItem, MenuItem, TabId, ViewTabId, WorkspaceEntity, WorkspaceHandle,
};
use serde_json::{Value, json};

use crate::lifecycle::{Wording, after_review, review_tabs_then};

const SAVE_CMD: &str = "tabs.menu.save";
const SHOW_IN_FOLDER_CMD: &str = "tabs.menu.show_in_folder";
const COPY_PATH_CMD: &str = "tabs.menu.copy_path";
const SWITCH_CMD: &str = "tabs.menu.switch";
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

fn tab_json(tab: TabId) -> Value {
    match tab {
        TabId::Document(id) => json!({ "document": id.0 }),
        TabId::View(id) => json!({ "view": id.0 }),
    }
}

fn tab_from(value: &Value) -> Option<TabId> {
    let number = |key| value.get(key).and_then(Value::as_u64);
    number("document")
        .map(|id| DocumentId(id).into())
        .or_else(|| number("view").map(|id| ViewTabId(id).into()))
}

fn tab_arg(args: &Value) -> Result<TabId, CommandError> {
    tab_from(args)
        .ok_or_else(|| CommandError::InvalidArgs("missing numeric `document` or `view`".into()))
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
            review_tabs_then(&tabs, wording, move |cx| close_now(closing, cx), cx);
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

fn confirm_close_all(cx: &mut App) -> Result<Value, CommandError> {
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
    let dialogs = crate::chrome::dialog_host(cx)
        .ok_or_else(|| CommandError::Execution("the main window is not open".into()))?;
    dialogs.update(cx, |dialogs, cx| dialogs.open(spec, cx));
    Ok(Value::Null)
}

/// Builds qt-final's `DocumentTabMenu` rows for a right-clicked tab or the empty tab strip.
/// "Switch to" puts the chosen tab in the place of `first_visible`, so it can be seen.
pub fn tab_menu_items(tab: Option<TabId>, first_visible: Option<TabId>, cx: &App) -> Vec<MenuItem> {
    let (open_tabs, dirty, destination, switch_rows) = cx
        .try_global::<WorkspaceHandle>()
        .map(|handle| {
            let ws = handle.0.read(cx);
            let current = ws.current_tab(ws.active_window());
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
            let switch_rows = ws
                .tabs()
                .iter()
                .filter_map(|&open| {
                    let name = match open {
                        TabId::Document(id) => ws.tab_name(id, cx)?,
                        TabId::View(id) => ws.view_state(id)?.title.to_string(),
                    };
                    let mut args = tab_json(open);
                    args["first_visible"] = first_visible.map_or(Value::Null, tab_json);
                    Some(MenuItem::Literal(Box::new(
                        LiteralMenuItem::new(SWITCH_CMD, name)
                            .args(args)
                            .checked(current == Some(open)),
                    )))
                })
                .collect::<Vec<_>>();
            (ws.tabs().to_vec(), dirty, destination, switch_rows)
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
    items.extend([
        switch_to,
        MenuItem::Separator,
        MenuItem::Literal(Box::new(
            row(
                "GLOBAL_MOVE_TAB_TO_NEW_WINDOW",
                "tabs-move-tab-to-new-window",
                "tab-to-new-window",
            )
            .args(tab_json(id)),
        )),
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
        reg.register_handler(CLOSE_CMD, |args, _, cx| {
            close_tabs(tabs_arg(args)?, Wording::Tab, cx);
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_ALL_CMD, |_, _, cx| confirm_close_all(cx));
    });
}
