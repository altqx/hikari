use std::cmp::Ordering;

use gpui::{App, Context, Entity, SharedString, Window};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    ContextMenuSpec, DocumentSessionEntity, LiteralMenuItem, LogNoticeRequest, LogSeverity,
    MenuItem, WorkspaceHandle, post_notice, show_context_menu,
};
use hikari_tools::style_manager::{
    CleanResult, StyleMove, clean_document_styles, document_styles, move_document_styles,
    move_styles, sort_document_styles, sort_styles,
};

use crate::dialog_window::open_dialog_of;
use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::{STYLE_MANAGER_DIALOG_ID, StyleStep};

pub const CLEAN_STYLES_COMMAND_ID: &str = "GLOBAL_STYLE_MANAGER_CLEAN_STYLE";

const MOVE_TO_TOP: &str = "MoveToTop";
const MOVE_TO_BOTTOM: &str = "MoveToBottom";
const SORT_BY_NAME: &str = "SortByName";
const CLEAN: &str = "Clean";
const SAVE_TO_CLOUD: &str = "SaveToCloud";
const COPY_CLOUD_TO_CATALOGUE: &str = "CopyCloudToCatalogue";
const REFRESH_CLOUD: &str = "RefreshCloud";

fn by_name(a: &[u8], b: &[u8]) -> Ordering {
    hikari_text_services::collate(&String::from_utf8_lossy(a), &String::from_utf8_lossy(b))
}

/// Deletes the file's unused styles and says which, or that there are none.
fn delete_unused_styles(
    session: &Entity<DocumentSessionEntity>,
    cx: &mut App,
) -> Option<CleanResult> {
    let result = session
        .update(cx, |session, cx| {
            session.update_session(cx, clean_document_styles)
        })
        .ok()?;
    let notice = crate::with_app_i18n(cx, |i18n| {
        let deleted: Vec<_> = result
            .deleted
            .iter()
            .map(|name| String::from_utf8_lossy(name))
            .collect();
        let (title, text) = if deleted.is_empty() {
            (
                i18n.get("styles-no-unused-styles").into_owned(),
                i18n.get("styles-every-style-is-used-by").into_owned(),
            )
        } else {
            let mut count = FluentArgs::new();
            count.set("count", FluentValue::from(deleted.len() as i64));
            (
                i18n.format("styles-deleted-unused-styles", &count),
                format!(
                    "{}\n{}",
                    deleted.join(", "),
                    i18n.get("styles-undo-puts-them-back")
                ),
            )
        };
        let listed = |names: &[Vec<u8>]| match names {
            [] => i18n.get("styles-none").into_owned(),
            names => names
                .iter()
                .map(|name| format!("{}\n", String::from_utf8_lossy(name)))
                .collect(),
        };
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(listed(&result.used)));
        args.set("arg2", FluentValue::from(listed(&result.deleted)));
        LogNoticeRequest::new(LogSeverity::Info, title, text)
            .details(i18n.format("styles-styles-used-styles-deleted", &args))
    });
    post_notice(cx, notice);
    Some(result)
}

/// "Delete unused styles" as a command: through the Style manager while it is open.
pub(crate) fn run_clean_styles(cx: &mut App) {
    if let Some(window) = open_dialog_of::<StyleManagerView>(STYLE_MANAGER_DIALOG_ID, cx)
        && window
            .update(cx, |view, window, cx| view.clean_file_styles(window, cx))
            .is_ok()
    {
        return;
    }
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).active_session_entity());
    if let Some(session) = session {
        delete_unused_styles(&session, cx);
    }
}

impl StyleManagerView {
    fn clean_file_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor().active && !self.editor().in_store {
            self.leave_for(StyleStep::DeleteUnused, window, cx);
        } else {
            self.delete_unused(window, cx);
        }
    }

    pub(crate) fn delete_unused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session(cx) else {
            return;
        };
        let before = document_styles(session.read(cx).session()).unwrap_or_default();
        let Some(result) = delete_unused_styles(&session, cx) else {
            return;
        };
        self.see_document(cx);
        let stays = |row: usize| !result.deleted.contains(&before[row].name);
        let still_chosen: Vec<usize> = self
            .doc_selected()
            .iter()
            .filter(|&&row| row < before.len() && stays(row))
            .map(|&row| (0..row).filter(|&earlier| stays(earlier)).count())
            .collect();
        if !self.editor().active || self.editor().in_store {
            self.set_doc_selected(still_chosen, cx);
        } else {
            let wanted = if still_chosen.is_empty() {
                vec![0]
            } else {
                still_chosen
            };
            self.set_doc_selected(Vec::new(), cx);
            let rows = self.shown_of(false, &wanted, cx);
            self.choose_rows(false, rows, window, cx);
        }
    }

    pub(crate) fn move_selected(
        &mut self,
        store: bool,
        to: StyleMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut rows = self.selected_rows(store).to_vec();
        if rows.is_empty() {
            return;
        }
        rows.sort_unstable();
        let moved = if store {
            self.change_catalogue(|styles| move_styles(styles, rows, to), cx)
        } else {
            self.active_session(cx).and_then(|session| {
                session.update(cx, |session, cx| {
                    session
                        .update_session(cx, |session| move_document_styles(session, rows, to))
                        .ok()
                })
            })
        };
        self.see_document(cx);
        if let Some(rows) = moved {
            self.follow_rows(store, rows, window, cx);
        }
    }

    pub fn sort_by_name(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = if store {
            self.change_catalogue(|styles| sort_styles(styles, Some(&by_name)), cx)
        } else {
            self.active_session(cx).and_then(|session| {
                session.update(cx, |session, cx| {
                    session
                        .update_session(cx, |session| sort_document_styles(session, Some(&by_name)))
                        .ok()
                })
            })
        };
        self.see_document(cx);
        if let Some(order) = order {
            let chosen = self.selected_rows(store);
            let rows = (0..order.len())
                .filter(|&row| chosen.contains(&order[row]))
                .collect();
            self.follow_rows(store, rows, window, cx);
        }
    }

    pub(crate) fn open_more_menu(
        &mut self,
        store: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = !self.selected_rows(store).is_empty();
        let in_cloud = store && self.catalogs.in_cloud();
        let cloud_enabled = self.catalogs.cloud_enabled();
        let can_save_to_cloud =
            cloud_enabled && !self.catalogs.cloud_offline() && !self.catalogs.cloud_at_limit();
        let prefix = if store { "store" } else { "ass" };
        let item = |action: &str, icon: &'static str, label: &str, enabled: bool| {
            let label = SharedString::from(self.i18n.read(cx).get(label).into_owned());
            MenuItem::from(
                LiteralMenuItem::new(format!("{prefix}{action}"), label)
                    .icon(icon)
                    .enabled(enabled),
            )
        };
        let items = if in_cloud {
            vec![
                item(
                    COPY_CLOUD_TO_CATALOGUE,
                    "styles",
                    "styles-cloud-copy-to-catalogue",
                    chosen && !self.local_catalogue_read_only(),
                ),
                MenuItem::Separator,
                item(REFRESH_CLOUD, "sync", "styles-cloud-refresh", true),
            ]
        } else {
            let mut base = vec![
                item(MOVE_TO_TOP, "move-to-top", "styles-move-to-top", chosen),
                item(
                    MOVE_TO_BOTTOM,
                    "move-to-bottom",
                    "styles-move-to-bottom",
                    chosen,
                ),
                item(SORT_BY_NAME, "sort", "styles-sort-by-name", true),
            ];
            if cloud_enabled {
                base.push(MenuItem::Separator);
                base.push(item(
                    SAVE_TO_CLOUD,
                    "sync",
                    "styles-cloud-save-to-cloud",
                    chosen && can_save_to_cloud,
                ));
            }
            if !store {
                base.push(MenuItem::Separator);
                base.push(item(CLEAN, "delete", "styles-delete-unused-styles", true));
            }
            base
        };
        let view = cx.entity().downgrade();
        let bounds = self.more_button_bounds(store).get();
        let menu = ContextMenuSpec::new(bounds.bottom_left(), items)
            .below_right(bounds)
            .on_activate(move |command, _, window, cx| {
                let action = command.strip_prefix(prefix).unwrap_or(command).to_owned();
                view.update(cx, |this, cx| {
                    match action.as_str() {
                        MOVE_TO_TOP => this.move_selected(store, StyleMove::ToStart, window, cx),
                        MOVE_TO_BOTTOM => this.move_selected(store, StyleMove::ToEnd, window, cx),
                        SORT_BY_NAME => this.sort_by_name(store, window, cx),
                        CLEAN => this.clean_file_styles(window, cx),
                        SAVE_TO_CLOUD => this.leave_for(
                            StyleStep::SaveToCloud {
                                from_store: store,
                                row: None,
                            },
                            window,
                            cx,
                        ),
                        COPY_CLOUD_TO_CATALOGUE => this.leave_for(
                            StyleStep::CopyAcross {
                                to: crate::style_catalogue_actions::CopyTarget::LocalCatalogue,
                                row: None,
                            },
                            window,
                            cx,
                        ),
                        REFRESH_CLOUD => this.refresh_cloud_styles(cx),
                        _ => return false,
                    }
                    true
                })
                .unwrap_or(false)
            });
        show_context_menu(window, cx, menu);
    }
}
