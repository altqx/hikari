use std::cell::OnceCell;
use std::collections::HashMap;

use gpui::{Bounds, Pixels, SharedString};
use hikari_a11y::core::{
    A11yColumnKey, A11yLineKey, FoldState, ViewportWindow, VirtualTableSource,
};
use hikari_grid_core::{FoldState as GridFoldState, GridColumn, ShownRow};
use hikari_i18n::{FluentArgs, FluentValue, I18n};

use crate::view::GridView;

thread_local! {
    static BUNDLED_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

pub(crate) fn with_bundled_i18n<R>(f: impl FnOnce(&I18n) -> R) -> R {
    BUNDLED_I18N.with(|cell| f(cell.get_or_init(I18n::bundled)))
}

const MARK_NOTE: &str = "\u{FFFC}";

#[derive(Clone, Debug)]
pub(crate) struct GridA11yStrings {
    pub(crate) table_name: SharedString,
    pub(crate) changed: SharedString,
    pub(crate) changed_saved: SharedString,
    pub(crate) unconfirmed: SharedString,
    pub(crate) bookmarked: SharedString,
    pub(crate) uncommitted: SharedString,
    pub(crate) runs_not_placed: SharedString,
    pub(crate) folded: SharedString,
    pub(crate) unfolded: SharedString,
    pub(crate) read_only: SharedString,
    marked_by: SharedString,
    qc_notes: HashMap<usize, SharedString>,
    notes: HashMap<usize, SharedString>,
    pub(crate) generation: u64,
}

impl GridA11yStrings {
    pub(crate) fn from_i18n(i18n: &I18n, generation: u64) -> Self {
        let text = |key: &str| SharedString::from(i18n.get(key).into_owned());
        let mut marker = FluentArgs::new();
        marker.set("arg1", FluentValue::from(MARK_NOTE));
        Self {
            table_name: text("grid-subtitle-lines"),
            changed: text("grid-changed"),
            changed_saved: text("grid-changed-saved"),
            unconfirmed: text("grid-unconfirmed"),
            bookmarked: text("grid-bookmarked"),
            uncommitted: text("grid-uncommitted"),
            runs_not_placed: text("grid-runs-not-placed"),
            folded: text("grid-folded"),
            unfolded: text("grid-unfolded"),
            read_only: text("grid-read-only"),
            marked_by: i18n.format("grid-marked-by", &marker).into(),
            qc_notes: HashMap::new(),
            notes: HashMap::new(),
            generation,
        }
    }

    pub(crate) fn add_qc_notes(&mut self, i18n: &I18n, counts: impl Iterator<Item = usize>) {
        for count in counts {
            self.qc_notes
                .entry(count)
                .or_insert_with(|| counted(i18n, "grid-qc-note-s", count));
        }
    }

    pub(crate) fn add_notes(&mut self, i18n: &I18n, counts: impl Iterator<Item = usize>) {
        for count in counts {
            self.notes
                .entry(count)
                .or_insert_with(|| counted(i18n, "grid-note-s", count));
        }
    }

    pub(crate) fn qc_notes(&self, count: usize) -> String {
        shown_count(&self.qc_notes, count)
    }

    pub(crate) fn notes(&self, count: usize) -> String {
        shown_count(&self.notes, count)
    }

    pub(crate) fn marked_by(&self, note: &str) -> String {
        self.marked_by.replace(MARK_NOTE, note)
    }
}

fn counted(i18n: &I18n, id: &str, count: usize) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(count as i64));
    i18n.format(id, &args).into()
}

fn shown_count(words: &HashMap<usize, SharedString>, count: usize) -> String {
    words
        .get(&count)
        .map_or_else(|| count.to_string(), SharedString::to_string)
}

pub(crate) fn format_selection_announcement(i18n: &I18n, shown: usize, hidden: usize) -> String {
    let total = shown.saturating_add(hidden);
    if total == 0 {
        return String::new();
    }
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(total as i64));
    if hidden > 0 {
        args.set("arg1", FluentValue::from(hidden as i64));
        i18n.format("grid-selected-hidden", &args)
    } else {
        i18n.format("grid-selected", &args)
    }
}

/// Formats the localized Grid dock pane description (`"Editing: <file>"` or `"No document open"`).
pub fn format_grid_panel_description(i18n: &I18n, filename: Option<&str>) -> SharedString {
    match filename.filter(|name| !name.is_empty()) {
        Some(name) => {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name));
            SharedString::from(i18n.format("grid-editing", &args))
        }
        None => SharedString::from(i18n.get("grid-no-document-open").into_owned()),
    }
}

pub(crate) fn column_from_a11y_key(key: A11yColumnKey) -> Option<GridColumn> {
    GridColumn::ALL.get(key.0 as usize).copied()
}

/// Read-only [`VirtualTableSource`] adapter borrowing [`GridView`] for one active-a11y frame.
pub struct GridTableSource<'a> {
    view: &'a GridView,
    strings: &'a GridA11yStrings,
}

impl<'a> GridTableSource<'a> {
    pub(crate) fn new(view: &'a GridView, strings: &'a GridA11yStrings) -> Self {
        Self { view, strings }
    }

    fn window_rect(&self, rect: Bounds<Pixels>) -> Option<[f64; 4]> {
        let w = f64::from(rect.size.width);
        let h = f64::from(rect.size.height);
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let origin = self.view.origin_point();
        Some([
            f64::from(origin.x + rect.origin.x),
            f64::from(origin.y + rect.origin.y),
            w,
            h,
        ])
    }
}

impl VirtualTableSource for GridTableSource<'_> {
    fn table_name(&self) -> String {
        self.strings.table_name.to_string()
    }

    fn row_count(&self) -> usize {
        self.view.row_count()
    }

    fn column_count(&self) -> usize {
        self.view.column_count()
    }

    fn column_key(&self, visible_col: usize) -> A11yColumnKey {
        self.view
            .layout
            .column(visible_col)
            .map_or(A11yColumnKey(visible_col as u16), |col| {
                A11yColumnKey(col as u16)
            })
    }

    fn column_title(&self, visible_col: usize) -> String {
        self.view.column_title(visible_col).to_owned()
    }

    fn line_key(&self, visible_row: usize) -> Option<A11yLineKey> {
        self.view.key_at_row(visible_row).map(A11yLineKey)
    }

    fn row_of_line(&self, line: A11yLineKey) -> Option<usize> {
        self.view.row_of_key(line.0)
    }

    fn cell_text(&self, visible_row: usize, visible_col: usize) -> String {
        self.view.cell_text(visible_row, visible_col)
    }

    fn row_state_text(&self, visible_row: usize) -> String {
        self.view.row_state_text(visible_row, self.strings)
    }

    fn fold_state(&self, visible_row: usize, visible_col: usize) -> FoldState {
        if self.view.layout.column(visible_col) != Some(GridColumn::Text) {
            return FoldState::None;
        }
        let state = match self.view.filter.shown_row(visible_row) {
            Some(ShownRow::Line(row)) => self.view.model.fold_state(row),
            Some(ShownRow::Made(row)) => self.view.made_row_fold_state(row),
            None => GridFoldState::NotRunFirst,
        };
        match state {
            GridFoldState::NotRunFirst => FoldState::None,
            GridFoldState::Folded => FoldState::Collapsed,
            GridFoldState::Unfolded => FoldState::Expanded,
        }
    }

    fn is_row_selected(&self, visible_row: usize) -> bool {
        match self.view.filter.shown_row(visible_row) {
            Some(ShownRow::Line(row)) => self.view.model.is_selected(row),
            Some(ShownRow::Made(row)) => self.view.made.cursor() == Some(row),
            None => false,
        }
    }

    fn hidden_selected_count(&self) -> usize {
        self.view.hidden_selected_count()
    }

    fn shown_selected_count(&self) -> usize {
        self.view.shown_selected_count()
    }

    fn active_cell(&self) -> Option<(usize, usize)> {
        self.view
            .current_row()
            .map(|row| (row, self.view.current_column()))
    }

    fn viewport(&self) -> ViewportWindow {
        self.view.a11y_viewport()
    }

    fn cell_bounds(&self, visible_row: usize, visible_col: usize) -> Option<[f64; 4]> {
        if !self.view.a11y_viewport().row_range().contains(&visible_row) {
            return None;
        }
        self.window_rect(self.view.cell_rect(visible_row, visible_col))
    }

    fn header_bounds(&self, visible_col: usize) -> Option<[f64; 4]> {
        self.window_rect(self.view.layout.header_cell_rect(visible_col))
    }
}
