use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Context, Entity, Window};
use hikari_hss_session::HssBinding;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    DialogButton, DialogButtonRole, DialogSpec, DocumentSessionEntity, LogSeverity, NoticeSeverity,
    ShellPreferences, ToastAction, ToastButton, ToastHandle, ToastLevel, log_notice,
    post_undo_notice, show_dialog,
};
use hikari_subtitle::StyleValues;
use hikari_tools::style_manager::{
    StyleCatalogs, StyleList, Tier, document_styles, free_style_name_in, names_of,
};

use crate::dialog_window::open_dialog_of;
use crate::style_manager_panel::{StyleManagerView, StyleSet, write_document_styles};
use crate::style_manager_window::{STYLE_MANAGER_DIALOG_ID, StyleCatalogDir, push_notice, text};
use crate::style_use::StyleUse;
use crate::{refused_edit_key, with_app_i18n};

struct DeletedStyles {
    catalogue: Vec<u8>,
    tier: Tier,
    project_root: PathBuf,
    styles: Vec<(usize, StyleValues)>,
}

fn put_back(into: &mut StyleList, deleted: &[(usize, StyleValues)]) -> Vec<usize> {
    deleted
        .iter()
        .map(|(row, style)| {
            let names = names_of(into);
            let mut style = style.clone();
            if names.contains(&style.name) {
                style.name = free_style_name_in(&names, &style.name);
            }
            let row = (*row).min(into.len());
            into.insert(row, style);
            row
        })
        .collect()
}

fn with_arg(key: &str, name: &'static str, value: FluentValue<'static>, cx: &App) -> String {
    with_app_i18n(cx, |i18n| {
        let mut args = FluentArgs::new();
        args.set(name, value);
        i18n.format(key, &args)
    })
}

fn deleted_title(names: &[Vec<u8>], cx: &App) -> String {
    match names {
        [name] => with_arg("styles-deleted-style", "arg1", text(name).into(), cx),
        names => with_arg(
            "styles-deleted-styles",
            "count",
            (names.len() as i64).into(),
            cx,
        ),
    }
}

fn refuse_change(session: &Entity<DocumentSessionEntity>, title_key: &str, cx: &mut App) {
    let reason = refused_edit_key(session.read(cx).session());
    let (title, reason) = with_app_i18n(cx, |i18n| {
        (
            i18n.get(title_key).into_owned(),
            reason.map_or_else(String::new, |key| i18n.get(key).into_owned()),
        )
    });
    push_notice(ToastLevel::Warning, title, reason, cx);
}

pub(crate) fn delete_document_styles(
    session: &Entity<DocumentSessionEntity>,
    rows: &[usize],
    cx: &mut App,
) -> bool {
    let Some(current) = document_styles(session.read(cx).session()) else {
        return false;
    };
    let (kept, origin): (StyleList, Vec<Option<usize>>) = current
        .iter()
        .enumerate()
        .filter(|(row, _)| !rows.contains(row))
        .map(|(row, style)| (style.clone(), Some(row)))
        .unzip();
    let names: Vec<Vec<u8>> = (rows.iter())
        .filter_map(|&row| Some(current.get(row)?.name.clone()))
        .collect();
    if names.is_empty() {
        return false;
    }
    let mut style_use = StyleUse::default();
    style_use.follow(Some(session.read(cx).document()));
    let mut counted = names.clone();
    counted.sort_unstable();
    counted.dedup();
    let lines: usize = counted.iter().map(|name| style_use.lines(name)).sum();

    let set = StyleSet {
        styles: &kept,
        origin: &origin,
        ..StyleSet::default()
    };
    let written = session.update(cx, |session, cx| {
        session.update_session(cx, |session| write_document_styles(session, set))
    });
    if written.is_err() {
        refuse_change(session, "styles-delete", cx);
        return false;
    }
    let used_by = with_arg("styles-used-by-lines", "count", (lines as i64).into(), cx);
    post_undo_notice(session, deleted_title(&names, cx), used_by, cx);
    true
}

pub(crate) fn duplicate_document_style(
    session: &Entity<DocumentSessionEntity>,
    row: usize,
    cx: &mut App,
) -> Option<usize> {
    let mut styles = document_styles(session.read(cx).session())?;
    let mut copy = styles.get(row)?.clone();
    let source = copy.name.clone();
    copy.name = with_arg("styles-copy-of", "arg1", text(&source).into(), cx).into_bytes();
    let taken = names_of(&styles);
    if taken.contains(&copy.name) {
        copy.name = free_style_name_in(&taken, &copy.name);
    }
    let name = copy.name.clone();
    let origin: Vec<Option<usize>> = (0..styles.len()).map(Some).chain([None]).collect();
    styles.push(copy);
    let direction = HssBinding::of(session.read(cx).document())
        .map(|binding| (vec![name.clone()], binding.style_direction(&source)));
    let set = StyleSet {
        styles: &styles,
        origin: &origin,
        rename: None,
        copy: Some((source.clone(), name.clone())),
        direction,
    };
    let written = session.update(cx, |session, cx| {
        session.update_session(cx, |session| write_document_styles(session, set))
    });
    if written.is_err() {
        refuse_change(session, "styles-duplicate", cx);
        return None;
    }
    let title = with_arg("styles-duplicated-style", "arg1", text(&source).into(), cx);
    let named = with_arg("styles-the-copy-is-named", "arg1", text(&name).into(), cx);
    post_undo_notice(session, title, named, cx);
    Some(styles.len() - 1)
}

fn notices_offer_undo(cx: &App) -> bool {
    cx.try_global::<ShellPreferences>()
        .is_none_or(|preferences| preferences.toasts_enabled)
}

impl DeletedStyles {
    fn put_back(&self, cx: &mut App) {
        let in_window =
            open_dialog_of::<StyleManagerView>(STYLE_MANAGER_DIALOG_ID, cx).and_then(|window| {
                window
                    .update(cx, |view, _, cx| view.put_back(self, cx))
                    .ok()
            });
        if in_window == Some(true) {
            return;
        }
        let Some(directory) = cx.try_global::<StyleCatalogDir>().map(|dir| dir.0.clone()) else {
            return;
        };
        let mut catalogs = StyleCatalogs::new(directory);
        catalogs.set_project_root(self.project_root.clone());
        let is_writable = catalogs.choose_in(&self.catalogue, self.tier) && !catalogs.read_only();
        if is_writable {
            put_back(catalogs.styles_mut(), &self.styles);
            catalogs.mark_changed();
        }
        if !is_writable || !catalogs.save() {
            let reason = with_arg(
                "styles-could-not-save-the-catalogue",
                "arg1",
                text(&self.catalogue).into(),
                cx,
            );
            let title = with_app_i18n(cx, |i18n| i18n.get("styles-style-catalogue").into_owned());
            log_notice(cx, LogSeverity::Error, title, reason);
        }
    }
}

impl StyleManagerView {
    fn put_back(&mut self, deleted: &DeletedStyles, cx: &mut Context<Self>) -> bool {
        let is_shown = !self.catalogs.from_plugin()
            && self.catalogs.current() == deleted.catalogue
            && self.catalogs.current_tier() == deleted.tier
            && self.catalogs.project_root() == deleted.project_root;
        if !is_shown {
            return false;
        }
        let Some(rows) = self.change_catalogue(|styles| put_back(styles, &deleted.styles), cx)
        else {
            return false;
        };
        let moved = |row: usize| {
            rows.iter()
                .fold(row, |row, &added| row + usize::from(added <= row))
        };
        self.store_selected
            .iter_mut()
            .for_each(|row| *row = moved(*row));
        if self.editor.in_store {
            self.editor.row = self.editor.row.map(moved);
        }
        let cursor = &mut self.ui.cursors[1].row;
        *cursor = cursor.map(moved);
        cx.notify();
        true
    }

    pub fn delete_selected(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut rows = self.selected_rows(store).to_vec();
        if rows.is_empty() || store && self.catalogs.read_only() {
            return;
        }
        rows.sort_unstable();
        if !store {
            let Some(session) = self.active_session(cx) else {
                return;
            };
            if delete_document_styles(&session, &rows, cx) {
                self.see_document(cx);
                self.choose_what_is_left(false, window, cx);
            }
        } else if self.catalogs.in_cloud() || !notices_offer_undo(cx) {
            self.ask_delete_from_catalogue(rows, window, cx);
        } else if let Some(deleted) = self.delete_from_catalogue(&rows, window, cx) {
            Self::offer_to_put_back(deleted, cx);
        }
    }

    fn ask_delete_from_catalogue(
        &mut self,
        rows: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = match rows.as_slice() {
            [row] => {
                let name = self
                    .catalogs
                    .styles()
                    .get(*row)
                    .map(|style| text(&style.name));
                let name = FluentValue::from(name.unwrap_or_default());
                self.tf("styles-delete-the-style", &[("arg1", name)], cx)
            }
            rows => {
                let count = FluentValue::from(rows.len() as i64);
                self.tf("styles-delete-the-styles", &[("count", count)], cx)
            }
        };
        let since = self.lists_key(cx);
        let (view, host) = (cx.entity().downgrade(), window.window_handle());
        let spec = DialogSpec::new("styleDeleteFromCatalogue", "styles-delete")
            .message(question)
            .detail(self.t("styles-this-can-t-be-undone", cx))
            .severity(NoticeSeverity::Warning)
            .buttons(vec![
                DialogButton::new("delete", "styles-delete", DialogButtonRole::Danger),
                DialogButton::new("cancel", "styles-cancel", DialogButtonRole::Cancel),
            ])
            .default_button("cancel")
            .on_close(move |answer, cx| {
                if answer != Some("delete") {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if this.lists_key(cx) != since {
                                let title = this.t("styles-delete", cx);
                                let reason = this.t("styles-changed-nothing-deleted", cx);
                                push_notice(ToastLevel::Warning, title, reason, cx);
                            } else if this.catalogs.in_cloud() {
                                this.delete_from_cloud(&rows, window, cx);
                            } else {
                                this.delete_from_catalogue(&rows, window, cx);
                            }
                        })
                    });
                });
            });
        show_dialog(window, cx, spec);
    }

    fn delete_from_cloud(&mut self, rows: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some(cloud) = self.cloud_controller(cx) else {
            return;
        };
        let ids: Vec<String> = (rows.iter())
            .filter_map(|&row| self.catalogs.cloud_slot(row).map(|slot| slot.id.clone()))
            .collect();
        if let Err(err) = cloud.update(cx, |cloud, cx| cloud.delete_styles(&ids, cx)) {
            let title = self.t("styles-cloud-delete-failed", cx);
            let detail = self.format_cloud_error(err, cx);
            push_notice(ToastLevel::Warning, title, detail, cx);
            return;
        }
        self.sync_cloud_catalog(cloud, cx);
        self.choose_what_is_left(true, window, cx);
    }

    fn delete_from_catalogue(
        &mut self,
        rows: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DeletedStyles> {
        let mut styles = self.change_catalogue(
            |styles| {
                let mut deleted: Vec<_> = (rows.iter().rev())
                    .filter(|&&row| row < styles.len())
                    .copied()
                    .collect();
                deleted.dedup();
                let deleted = deleted.into_iter().map(|row| (row, styles.remove(row)));
                deleted.collect::<Vec<_>>()
            },
            cx,
        )?;
        styles.reverse();
        self.choose_what_is_left(true, window, cx);
        Some(DeletedStyles {
            catalogue: self.catalogs.current().to_vec(),
            tier: self.catalogs.current_tier(),
            project_root: self.catalogs.project_root().to_path_buf(),
            styles,
        })
    }

    fn offer_to_put_back(deleted: DeletedStyles, cx: &mut App) {
        let Some(toasts) = cx
            .try_global::<ToastHandle>()
            .map(|toasts| toasts.0.clone())
        else {
            return;
        };
        let names: Vec<_> = (deleted.styles.iter())
            .map(|(_, style)| style.name.clone())
            .collect();
        let title = deleted_title(&names, cx);
        let from = with_arg(
            "styles-from-the-catalogue-named",
            "arg1",
            text(&deleted.catalogue).into(),
            cx,
        );
        let undo: ToastAction = Arc::new(move |cx: &mut App| deleted.put_back(cx));
        let undo = ToastButton::new("main-window-undo-from-notice", Some(undo));
        toasts.update(cx, |host, cx| {
            host.push_notice_with_actions(ToastLevel::Success, title, from, vec![undo], cx);
        });
    }

    fn choose_what_is_left(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_selected_rows(store, Vec::new());
        let left = self.shown_of(store, &[0], cx);
        if self.editor.active && self.editor.in_store == store {
            self.choose_rows(store, left, window, cx);
        } else {
            self.set_selected_rows(store, left);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_tools::style_manager::default_style;

    #[test]
    fn deleted_styles_go_back_to_their_places_and_replace_nothing() {
        let list = |names: &[&str]| -> StyleList {
            let names = names.iter();
            names
                .map(|name| default_style(name.as_bytes().to_vec()))
                .collect()
        };
        let named = |styles: &StyleList| styles.iter().map(|s| text(&s.name)).collect::<Vec<_>>();
        let deleted = [
            (0, list(&["Main"]).remove(0)),
            (2, list(&["Sign"]).remove(0)),
        ];

        let mut left = list(&["Song", "Note"]);
        assert_eq!(put_back(&mut left, &deleted), [0, 2]);
        assert_eq!(named(&left), ["Main", "Song", "Sign", "Note"]);

        let mut remade = list(&["Sign"]);
        put_back(&mut remade, &deleted);
        assert_eq!(named(&remade), ["Main", "Sign", "Sign (2)"]);
    }
}
