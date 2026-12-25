use gpui::{Context, Window};
use hikari_i18n::FluentValue;
use hikari_shell::{DocumentSessionChanged, LogNoticeRequest, LogSeverity, post_notice};
use hikari_subtitle::StyleValues;
use hikari_tools::style_manager::document_styles;

use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::text;
use crate::style_still::{ScriptInfo, script_info_for_the_picture};

/// The active Line's row and style, and what of the script info changes the preview.
pub(crate) type SeenBesideStyles = (Option<(usize, Vec<u8>)>, Option<ScriptInfo>);

/// A style told apart from others of the same name by its place among them.
struct StyleKey<'a> {
    name: &'a [u8],
    copy: usize,
}

fn keys_of<'a>(styles: &'a [StyleValues], rows: &[usize]) -> Vec<StyleKey<'a>> {
    rows.iter()
        .filter_map(|&row| {
            let name = styles.get(row)?.name.as_slice();
            let copy = styles[..row].iter().filter(|s| s.name == name).count();
            Some(StyleKey { name, copy })
        })
        .collect()
}

fn rows_of(styles: &[StyleValues], keys: &[StyleKey<'_>]) -> Vec<usize> {
    let mut rows: Vec<usize> = keys
        .iter()
        .filter_map(|key| {
            let copies: Vec<usize> = (0..styles.len())
                .filter(|&row| styles[row].name == key.name)
                .collect();
            copies.get(key.copy).or(copies.last()).copied()
        })
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows
}

impl StyleManagerView {
    pub(crate) fn watch_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.see_document(cx);
        self.ui.document_sub = self.active_session(cx).map(|session| {
            cx.subscribe_in(
                &session,
                window,
                |this, _, change: &DocumentSessionChanged, window, cx| {
                    if change.diff.document {
                        this.follow_document(window, cx);
                    }
                },
            )
        });
    }

    /// Also after each change made here: only the changes of others are followed. Returns whether
    /// anything but the styles themselves is shown differently now.
    pub(crate) fn see_document(&mut self, cx: &Context<Self>) -> bool {
        let session = self.active_session(cx);
        let session = session.as_ref().map(|session| session.read(cx).session());
        let document = session.map(|session| session.document());
        self.ui.seen_styles = session.and_then(document_styles).unwrap_or_default();
        let counts_changed = self.ui.style_use.follow(document);

        let active = session.and_then(|session| session.selection().active);
        let line = active.and_then(|active| {
            let document = document?;
            Some((document.row(active)?, document.line(active)?.style.to_vec()))
        });
        let beside_styles = (line, document.map(script_info_for_the_picture));
        let changed = counts_changed || self.ui.seen_beside_styles != beside_styles;
        self.ui.seen_beside_styles = beside_styles;
        changed
    }

    fn follow_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::take(&mut self.ui.seen_styles);
        let changed = self.see_document(cx);
        if self.ui.seen_styles == before {
            if changed {
                cx.notify();
            }
            return;
        }
        cx.notify();
        let now = |rows: &[usize]| rows_of(&self.ui.seen_styles, &keys_of(&before, rows));
        let chosen = now(self.selected_rows(false));
        let cursor = self.ui.cursors[0].row;
        let cursor = cursor.and_then(|row| now(&[row]).first().copied());
        let edited = self.editor.row.and_then(|row| now(&[row]).first().copied());
        self.ui.cursors[0].row = cursor;

        let edits_file =
            self.editor.active && !self.editor.in_store && self.editor.original.is_some();
        if !edits_file {
            self.set_selected_rows(false, chosen);
            return;
        }
        if self.dirty() {
            if let Some(edited) = edited {
                self.set_selected_rows(false, chosen);
                self.rebase_edit(false, edited, window, cx);
                return;
            }
            self.report_dropped(self.t("styles-the-style-is-gone", cx).to_string(), cx);
        } else if edited.is_some() && self.selected_rows(false) == chosen {
            self.reopen_changed(window, cx);
            return;
        }
        self.drop_colour_pick(cx);
        let in_catalogue = self.selected_rows(true).to_vec();
        self.choose_rows(false, chosen, window, cx);
        self.set_selected_rows(true, in_catalogue);
    }

    /// Applies everything but a refused new name, and says so.
    pub(crate) fn apply_without_renaming(
        &mut self,
        refusal: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = self.editor.original.as_ref().map(|o| o.name.clone()) else {
            return false;
        };
        if self.edits_several() || self.editor.draft.name == name {
            return false;
        }
        let refused = std::mem::replace(&mut self.editor.draft.name, name.clone());
        self.forget_problem();
        if !self.apply_edit(window, cx) {
            return false;
        }
        let args = [
            ("arg1", FluentValue::from(text(&name))),
            ("arg2", FluentValue::from(refusal.to_owned())),
        ];
        let title = self.t("styles-style-not-renamed", cx);
        let kept = self.tf("styles-keeps-its-name-the-other", &args, cx);
        let notice = LogNoticeRequest::new(LogSeverity::Warning, title, kept);
        post_notice(cx, notice.details(text(&refused)));
        true
    }
}
