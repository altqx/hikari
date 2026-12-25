use gpui::{App, ClickEvent, Context, Focusable as _, KeyDownEvent, Window};
use hikari_tools::style_manager::{
    StyleMove, copy_style_changes, differing_fields, document_styles,
};

use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::StyleStep;

#[derive(Clone, Copy, Default)]
pub(crate) struct ListCursor {
    pub row: Option<usize>,
    anchor: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Only,
    Toggle,
    Extend,
}

fn picked(
    shown: &[usize],
    chosen: &[usize],
    anchor: Option<usize>,
    row: usize,
    pick: Pick,
) -> Vec<usize> {
    let place = |row| shown.iter().position(|&shown| shown == row);
    match (pick, anchor.and_then(place), place(row)) {
        (Pick::Toggle, ..) => {
            let mut rows = chosen.to_vec();
            match rows.iter().position(|&chosen| chosen == row) {
                Some(at) => {
                    rows.remove(at);
                }
                None => rows.push(row),
            }
            rows
        }
        (Pick::Extend, Some(from), Some(to)) => shown[from.min(to)..=from.max(to)].to_vec(),
        _ => vec![row],
    }
}

impl StyleManagerView {
    /// Whether the editor changes several styles at once.
    pub fn edits_several(&self) -> bool {
        let editor = self.editor();
        editor.active && editor.original.is_some() && self.selected_rows(editor.in_store).len() > 1
    }

    pub(crate) fn visible_rows<'a>(
        &self,
        store: bool,
        names: impl Iterator<Item = &'a [u8]>,
        cx: &App,
    ) -> Vec<usize> {
        let filter = self.filter_text(cx);
        let editor = self.editor();
        let held: &[usize] =
            if editor.active && editor.original.is_some() && editor.in_store == store {
                self.selected_rows(store)
            } else {
                &[]
            };
        names
            .enumerate()
            .filter(|(row, name)| {
                filter.is_empty()
                    || held.contains(row)
                    || String::from_utf8_lossy(name)
                        .to_lowercase()
                        .contains(&filter)
            })
            .map(|(row, _)| row)
            .collect()
    }

    fn shown_rows(&self, store: bool, cx: &App) -> Vec<usize> {
        if store {
            let names = self.catalogs.styles().iter().map(|s| s.name.as_slice());
            return self.visible_rows(store, names, cx);
        }
        let styles = self
            .active_session(cx)
            .and_then(|session| document_styles(session.read(cx).session()))
            .unwrap_or_default();
        self.visible_rows(store, styles.iter().map(|s| s.name.as_slice()), cx)
    }

    /// The `rows` the list shows, else the shown row nearest to the first of them.
    pub(crate) fn shown_of(&self, store: bool, rows: &[usize], cx: &App) -> Vec<usize> {
        let shown = self.shown_rows(store, cx);
        let kept: Vec<usize> = (rows.iter().copied())
            .filter(|row| shown.contains(row))
            .collect();
        let Some(&first) = rows.first().filter(|_| kept.is_empty()) else {
            return kept;
        };
        let nearest = shown.iter().find(|&&row| row >= first).or(shown.last());
        nearest.copied().into_iter().collect()
    }

    pub(crate) fn choose_rows(
        &mut self,
        store: bool,
        mut rows: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        rows.sort_unstable();
        self.set_selected_rows(!store, Vec::new());
        self.set_selected_rows(store, rows);
        self.open_chosen(store, window, cx);
        let chosen = self.selected_rows(store);
        let first = chosen.first().copied();
        let current = self.ui.cursors[usize::from(store)].row;
        if !current.is_some_and(|row| chosen.contains(&row)) {
            self.ui.cursors[usize::from(store)].row = first;
        }
        self.scroll_to_cursor(store, cx);
        cx.notify();
    }

    fn open_chosen(&mut self, store: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.forget_edit_state();
        let first = self.selected_rows(store).first().copied();
        if first
            .and_then(|row| self.open_edit(store, row, cx))
            .is_none()
        {
            self.set_selected_rows(store, Vec::new());
            self.end_edit(cx);
            return;
        }
        let differing = self.differing_in_selection(store, cx);
        self.editor.opened_mixed = differing;
        self.editor.mixed = differing;
        self.load_widgets(window, cx);
    }

    fn differing_in_selection(&self, store: bool, cx: &App) -> u32 {
        let rows = self.selected_rows(store);
        if rows.len() < 2 {
            return 0;
        }
        if store {
            return differing_fields(self.catalogs.styles(), rows);
        }
        self.active_session(cx)
            .and_then(|session| document_styles(session.read(cx).session()))
            .map_or(0, |styles| differing_fields(&styles, rows))
    }

    /// The same styles stay chosen at their new `rows`, and what was changed stays changed.
    pub(crate) fn follow_rows(
        &mut self,
        store: bool,
        rows: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.cursors[usize::from(store)].row = rows.first().copied();
        self.set_selected_rows(store, rows);
        let edited =
            self.editor.active && self.editor.in_store == store && self.editor.original.is_some();
        let first = self.selected_rows(store).first().copied();
        if edited
            && self.dirty()
            && let Some(first) = first
        {
            self.rebase_edit(store, first, window, cx);
        } else if edited {
            self.open_chosen(store, window, cx);
        }
        self.scroll_to_cursor(store, cx);
        cx.notify();
    }

    /// Opens the chosen styles of the file again if the edited one, or what they share, is new.
    pub(crate) fn reopen_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.opened_as_it_is(false, self.selected_rows(false).first().copied(), cx) {
            self.open_chosen(false, window, cx);
        }
    }

    fn opened_as_it_is(&self, store: bool, row: Option<usize>, cx: &App) -> bool {
        row.and_then(|row| self.style_at(store, row, cx)) == self.editor.original
            && self.differing_in_selection(store, cx) == self.editor.opened_mixed
    }

    pub(crate) fn rebase_edit(
        &mut self,
        store: bool,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.opened_as_it_is(store, Some(row), cx) {
            self.editor.row = Some(row);
            self.editor.cloud_id = (store && self.catalogs.in_cloud())
                .then(|| self.catalogs.cloud_slot(row).map(|s| s.id.clone()))
                .flatten();
            return;
        }
        let changed = self.changed_fields();
        let draft = self.editor.draft.clone();
        let renamed = (self.editor.original.as_ref()).is_some_and(|o| o.name != draft.name);
        let Some(opened) = self.open_edit(store, row, cx) else {
            return;
        };
        self.editor.opened_mixed = self.differing_in_selection(store, cx);
        self.editor.mixed = self.editor.opened_mixed & !changed;
        self.editor.draft = copy_style_changes(opened, &draft, changed);
        if renamed {
            self.editor.draft.name = draft.name;
        }
        self.load_widgets(window, cx);
    }

    fn pick_row(
        &mut self,
        store: bool,
        row: usize,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown_rows(store, cx);
        let cursor = self.ui.cursors[usize::from(store)];
        let rows = picked(&shown, self.selected_rows(store), cursor.anchor, row, pick);
        let extended = pick == Pick::Extend && rows.len() > 1;
        self.ui.cursors[usize::from(store)] = ListCursor {
            row: Some(row),
            anchor: if extended { cursor.anchor } else { Some(row) },
        };
        let step = StyleStep::Choose {
            store,
            rows,
            name_focus: false,
        };
        self.leave_for(step, window, cx);
    }

    pub(crate) fn click_row(
        &mut self,
        store: bool,
        row: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.list_focus(store, cx);
        window.focus(&focus, cx);
        let modifiers = event.modifiers();
        let pick = if modifiers.secondary(cx) {
            Pick::Toggle
        } else if modifiers.shift {
            Pick::Extend
        } else {
            Pick::Only
        };
        self.pick_row(store, row, pick, window, cx);
        if event.click_count() == 2 {
            self.focus_editor(window, cx);
        }
    }

    pub(crate) fn list_key(
        &mut self,
        store: bool,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        let key = keystroke.key.as_str();
        let to = match key {
            "home" => Some(StyleMove::ToStart),
            "up" => Some(StyleMove::Up),
            "down" => Some(StyleMove::Down),
            "end" => Some(StyleMove::ToEnd),
            _ => None,
        };
        match key {
            _ if modifiers.alt => {
                let Some(to) = to else {
                    return;
                };
                self.move_selected(store, to, window, cx);
            }
            "up" | "down" => {
                let shown = self.shown_rows(store, cx);
                let current = self.ui.cursors[usize::from(store)].row;
                let at = shown.iter().position(|&row| Some(row) == current);
                let next = match at {
                    Some(at) if key == "up" => at.saturating_sub(1),
                    Some(at) => (at + 1).min(shown.len() - 1),
                    None => 0,
                };
                if let Some(&row) = shown.get(next) {
                    let pick = if modifiers.shift {
                        Pick::Extend
                    } else {
                        Pick::Only
                    };
                    self.pick_row(store, row, pick, window, cx);
                }
            }
            "a" if modifiers.secondary(cx) => {
                let step = StyleStep::Choose {
                    store,
                    rows: self.shown_rows(store, cx),
                    name_focus: false,
                };
                self.leave_for(step, window, cx);
            }
            "delete" => self.delete_selected(store, window, cx),
            "enter"
                if self.editor.active
                    && self.editor.in_store == store
                    && !self.selected_rows(store).is_empty() =>
            {
                self.focus_editor(window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Enter and Down in the filter go to the first style that is shown.
    pub(crate) fn filter_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified()
            || !matches!(event.keystroke.key.as_str(), "enter" | "down")
        {
            return;
        }
        cx.stop_propagation();
        let first = [false, true]
            .into_iter()
            .find_map(|store| Some((store, *self.shown_rows(store, cx).first()?)));
        if let Some((store, row)) = first {
            let focus = self.list_focus(store, cx);
            hikari_shell::controls::focus_as_tab(&focus, window, cx);
            self.pick_row(store, row, Pick::Only, window, cx);
        }
    }

    pub(crate) fn window_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "f6" => self.cycle_regions(!modifiers.shift, window, cx),
            "f" if modifiers.secondary(cx) && !modifiers.shift && !modifiers.alt => {
                let filter = self.window_widgets(window, cx).filter.clone();
                window.focus(&filter.read(cx).focus_handle(cx), cx);
                filter.update(cx, |field, cx| field.select_all(window, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn cycle_regions(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let lists: Vec<_> = if self.active_session(cx).is_some() {
            vec![true, false]
        } else {
            vec![true]
        };
        let editor = lists.len();
        let at = lists
            .iter()
            .position(|&store| self.list_focus(store, cx).is_focused(window))
            .unwrap_or(editor);
        let step = if forward { 1 } else { editor };
        match lists.get((at + step) % (editor + 1)) {
            Some(&store) => {
                let focus = self.list_focus(store, cx);
                hikari_shell::controls::focus_as_tab(&focus, window, cx);
            }
            None => self.focus_editor(window, cx),
        }
        cx.notify();
    }

    fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let widgets = self.window_widgets(window, cx);
        let (name, font) = (widgets.name.clone(), widgets.font.clone());
        let focus = if self.edits_several() {
            font.read(cx).focus_handle(cx)
        } else {
            name.read(cx).focus_handle(cx)
        };
        window.focus(&focus, cx);
    }

    /// Styles the filter hides don't stay chosen, except the edited ones.
    pub(crate) fn drop_hidden(&mut self, cx: &mut Context<Self>) {
        for store in [true, false] {
            let shown = self.shown_rows(store, cx);
            let mut rows = self.selected_rows(store).to_vec();
            rows.retain(|row| shown.contains(row));
            self.set_selected_rows(store, rows);
        }
        cx.notify();
    }

    fn scroll_to_cursor(&mut self, store: bool, cx: &App) {
        let row = self.ui.cursors[usize::from(store)].row;
        let shown = self.shown_rows(store, cx);
        if let Some(at) = shown.iter().position(|&shown| Some(shown) == row) {
            self.ui.style_rows[usize::from(store)].reveal(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_follows_the_shown_rows_and_the_anchor() {
        let shown = [1, 4, 6, 9];
        let pick = |chosen: &[usize], anchor, row, how| picked(&shown, chosen, anchor, row, how);
        assert_eq!(pick(&[4], Some(4), 9, Pick::Extend), [4, 6, 9]);
        assert_eq!(pick(&[4, 6, 9], Some(4), 1, Pick::Extend), [1, 4]);
        assert_eq!(pick(&[1], Some(2), 6, Pick::Extend), [6], "a hidden anchor");
        assert_eq!(pick(&[1, 4], Some(4), 4, Pick::Toggle), [1]);
        assert_eq!(pick(&[1], Some(1), 9, Pick::Toggle), [1, 9]);
        assert_eq!(pick(&[1, 9], Some(1), 6, Pick::Only), [6]);
    }
}
