use std::ops::Range;

pub const MAX_FRAME_CELLS: usize = 1024;

/// Rows sent above and below the viewport, so a screen reader can step onto them and scroll.
const EDGE_ROWS: usize = 5;

/// Stable opaque identity of a subtitle row (matches `hikari_document::LineId` raw value).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct A11yLineKey(pub u64);

/// Stable opaque identity of a logical column (survives hiding or reordering other columns).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct A11yColumnKey(pub u16);

/// Stable identity of one cell across filtering and scrolling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellKey {
    pub line: A11yLineKey,
    pub column: A11yColumnKey,
}

/// Folded-run expand/collapse state for a text cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FoldState {
    None,
    Collapsed,
    Expanded,
}

/// Visible row window of a virtual table, excluding rows occluded by a horizontal scrollbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewportWindow {
    pub first_row: usize,
    pub visible_rows: usize,
    pub total_rows: usize,
}

impl ViewportWindow {
    /// Computes the shown-row window from pixel metrics, excluding rows under `horizontal_scrollbar_height`.
    pub fn from_pixel_metrics(
        content_y: f64,
        viewport_height: f64,
        horizontal_scrollbar_height: f64,
        row_height: f64,
        total_rows: usize,
    ) -> Self {
        if total_rows == 0 || !row_height.is_finite() || row_height <= 0.0 {
            return Self {
                first_row: 0,
                visible_rows: 0,
                total_rows,
            };
        }
        let usable_height = (viewport_height - horizontal_scrollbar_height.max(0.0)).max(0.0);
        let y = content_y.max(0.0);
        let first_row = ((y / row_height).floor() as usize).min(total_rows.saturating_sub(1));
        if usable_height <= 0.0 {
            return Self {
                first_row,
                visible_rows: 0,
                total_rows,
            };
        }
        let bottom_y = y + usable_height;
        let last_exclusive = ((bottom_y / row_height).ceil() as usize).min(total_rows);
        let visible_rows = last_exclusive.saturating_sub(first_row);
        Self {
            first_row,
            visible_rows,
            total_rows,
        }
    }

    /// Half-open visible row range clamped to `total_rows`.
    pub fn row_range(&self) -> Range<usize> {
        let start = self.first_row.min(self.total_rows);
        let end = start.saturating_add(self.visible_rows).min(self.total_rows);
        start..end
    }
}

/// Read-only snapshot source implemented by virtual tables (e.g. the subtitle Grid).
///
/// Methods are only invoked when accessibility is active.
pub trait VirtualTableSource {
    fn table_name(&self) -> String;
    fn row_count(&self) -> usize;
    fn column_count(&self) -> usize;
    fn column_key(&self, visible_col: usize) -> A11yColumnKey;
    fn column_title(&self, visible_col: usize) -> String;
    fn line_key(&self, visible_row: usize) -> Option<A11yLineKey>;
    fn cell_text(&self, visible_row: usize, visible_col: usize) -> String;
    fn row_state_text(&self, visible_row: usize) -> String;
    fn fold_state(&self, visible_row: usize, visible_col: usize) -> FoldState;
    fn is_row_selected(&self, visible_row: usize) -> bool;
    fn active_cell(&self) -> Option<(usize, usize)>;
    fn viewport(&self) -> ViewportWindow;
    fn cell_bounds(&self, visible_row: usize, visible_col: usize) -> Option<[f64; 4]>;
    fn header_bounds(&self, _visible_col: usize) -> Option<[f64; 4]> {
        None
    }
}

/// Snapshot of one visible column header.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnHeaderSnapshot {
    pub key: A11yColumnKey,
    pub visible_col: usize,
    pub title: String,
    pub bounds: Option<[f64; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CellSnapshot {
    pub key: CellKey,
    pub visible_row: usize,
    pub visible_col: usize,
    pub label: String,
    pub description: String,
    pub selected: bool,
    pub fold: FoldState,
    pub bounds: Option<[f64; 4]>,
}

/// Frame snapshot emitted to the GPUI AccessKit bridge when accessibility is active.
#[derive(Clone, Debug, PartialEq)]
pub struct TableFrameSnapshot {
    pub table_name: String,
    pub row_count: usize,
    pub column_count: usize,
    pub active_cell: Option<CellKey>,
    pub headers: Vec<ColumnHeaderSnapshot>,
    pub cells: Vec<CellSnapshot>,
}

/// Formats a cell's accessible description (`"<line>, <column>"` or `"<line>, <column>, <state>"`).
pub fn format_cell_description(line_number: &str, column_title: &str, row_state: &str) -> String {
    if row_state.is_empty() {
        format!("{line_number}, {column_title}")
    } else {
        format!("{line_number}, {column_title}, {row_state}")
    }
}

/// Builds the current frame's headers and at most `max_cells` cells (visible rows, the rows next to
/// them and always the active cell).
pub fn sync_frame(source: &dyn VirtualTableSource, max_cells: usize) -> TableFrameSnapshot {
    let row_count = source.row_count();
    let column_count = source.column_count();

    let headers: Vec<ColumnHeaderSnapshot> = (0..column_count)
        .map(|col| ColumnHeaderSnapshot {
            key: source.column_key(col),
            visible_col: col,
            title: source.column_title(col),
            bounds: source.header_bounds(col),
        })
        .collect();

    let active_coords = source
        .active_cell()
        .filter(|&(row, col)| row < row_count && col < column_count);
    let active_cell = active_coords.and_then(|(row, col)| {
        Some(CellKey {
            line: source.line_key(row)?,
            column: source.column_key(col),
        })
    });

    let mut cells = Vec::new();
    if max_cells > 0 && column_count > 0 && row_count > 0 {
        let range = source.viewport().row_range();
        let mut emitted_active = false;
        let ordered_rows = planned_rows(&range, active_coords.map(|(r, _)| r))
            .into_iter()
            .chain(nearby_rows(
                &range,
                active_coords.map(|(r, _)| r),
                row_count,
            ));
        let mut budget = max_cells;

        if let Some((active_row, active_col)) = active_coords
            && !range.contains(&active_row)
            && let Some(cell) = build_cell(source, active_row, active_col)
        {
            cells.push(cell);
            budget = budget.saturating_sub(1);
            emitted_active = true;
        }

        'rows: for row in ordered_rows {
            for col in 0..column_count {
                if budget == 0 {
                    break 'rows;
                }
                let is_active = active_coords == Some((row, col));
                if is_active && emitted_active {
                    continue;
                }
                if budget == 1 && !emitted_active && active_coords.is_some() && !is_active {
                    if let Some((ar, ac)) = active_coords
                        && let Some(cell) = build_cell(source, ar, ac)
                    {
                        cells.push(cell);
                    }
                    break 'rows;
                }
                if let Some(cell) = build_cell(source, row, col) {
                    if is_active {
                        emitted_active = true;
                    }
                    cells.push(cell);
                    budget -= 1;
                }
            }
        }

        cells.sort_unstable_by_key(|cell| (cell.visible_row, cell.visible_col));
    }

    TableFrameSnapshot {
        table_name: source.table_name(),
        row_count,
        column_count,
        active_cell,
        headers,
        cells,
    }
}

fn planned_rows(range: &Range<usize>, active_row: Option<usize>) -> Vec<usize> {
    let len = range.len();
    let mut rows = Vec::with_capacity(len);
    let Some(anchor) = active_row.filter(|r| range.contains(r)) else {
        rows.extend(range.clone());
        return rows;
    };
    rows.push(anchor);
    let mut delta = 1usize;
    while rows.len() < len {
        let mut progressed = false;
        if let Some(down) = anchor.checked_add(delta)
            && down < range.end
        {
            rows.push(down);
            progressed = true;
        }
        if let Some(up) = anchor.checked_sub(delta)
            && up >= range.start
        {
            rows.push(up);
            progressed = true;
        }
        if !progressed {
            break;
        }
        delta += 1;
    }
    rows
}

fn nearby_rows(
    viewport: &Range<usize>,
    active_row: Option<usize>,
    row_count: usize,
) -> impl Iterator<Item = usize> {
    let edge = if viewport.is_empty() { 0 } else { EDGE_ROWS };
    let above = viewport.start.saturating_sub(edge)..viewport.start;
    let below = viewport.end..viewport.end.saturating_add(edge).min(row_count);
    let sent = above.start..below.end;
    let around_active = active_row
        .filter(|_| edge > 0)
        .map_or(0..0, |row| row.saturating_sub(1)..(row + 2).min(row_count))
        .filter(move |row| !sent.contains(row));
    above.chain(below).chain(around_active)
}

fn build_cell(
    source: &dyn VirtualTableSource,
    visible_row: usize,
    visible_col: usize,
) -> Option<CellSnapshot> {
    let key = CellKey {
        line: source.line_key(visible_row)?,
        column: source.column_key(visible_col),
    };
    let line_number = source.cell_text(visible_row, 0);
    let column_title = source.column_title(visible_col);
    let row_state = source.row_state_text(visible_row);
    Some(CellSnapshot {
        key,
        visible_row,
        visible_col,
        label: source.cell_text(visible_row, visible_col),
        description: format_cell_description(&line_number, &column_title, &row_state),
        selected: source.is_row_selected(visible_row),
        fold: source.fold_state(visible_row, visible_col),
        bounds: source.cell_bounds(visible_row, visible_col),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeGrid {
        total_lines: usize,
        visible_lines: Vec<usize>,
        visible_cols: Vec<(u16, &'static str)>,
        active: Option<(usize, usize)>,
        folded_runs: HashMap<u64, FoldState>,
        row_states: HashMap<u64, String>,
        viewport: ViewportWindow,
    }

    const ALL_COLS: [(u16, &str); 13] = [
        (0, "#"),
        (1, "Layer"),
        (2, "Start"),
        (3, "End"),
        (4, "Duration"),
        (5, "Style"),
        (6, "Actor"),
        (7, "Effect"),
        (8, "L"),
        (9, "R"),
        (10, "V"),
        (11, "CPS"),
        (12, "Text"),
    ];

    impl FakeGrid {
        fn new(n: usize) -> Self {
            Self {
                total_lines: n,
                visible_lines: (1..=n).collect(),
                visible_cols: ALL_COLS.to_vec(),
                active: Some((0, 12)),
                folded_runs: HashMap::new(),
                row_states: HashMap::new(),
                viewport: ViewportWindow {
                    first_row: 0,
                    visible_rows: 10.min(n),
                    total_rows: n,
                },
            }
        }

        fn filter_visible(&mut self, predicate: impl Fn(usize) -> bool) {
            self.visible_lines = (1..=self.total_lines).filter(|&id| predicate(id)).collect();
            self.viewport.total_rows = self.visible_lines.len();
            self.viewport.visible_rows = self.viewport.visible_rows.min(self.visible_lines.len());
        }

        fn hide_columns(&mut self, hidden_mask: u16) {
            self.visible_cols = ALL_COLS
                .iter()
                .copied()
                .filter(|&(bit, _)| (hidden_mask & (1 << bit)) == 0)
                .collect();
        }
    }

    impl VirtualTableSource for FakeGrid {
        fn table_name(&self) -> String {
            "Subtitle lines".into()
        }

        fn row_count(&self) -> usize {
            self.visible_lines.len()
        }

        fn column_count(&self) -> usize {
            self.visible_cols.len()
        }

        fn column_key(&self, visible_col: usize) -> A11yColumnKey {
            A11yColumnKey(self.visible_cols[visible_col].0)
        }

        fn column_title(&self, visible_col: usize) -> String {
            self.visible_cols[visible_col].1.into()
        }

        fn line_key(&self, visible_row: usize) -> Option<A11yLineKey> {
            self.visible_lines
                .get(visible_row)
                .map(|&id| A11yLineKey(id as u64))
        }

        fn cell_text(&self, visible_row: usize, visible_col: usize) -> String {
            let line = self.visible_lines[visible_row];
            match self.visible_cols[visible_col].0 {
                0 => line.to_string(),
                12 => format!("line {line}"),
                _ => String::new(),
            }
        }

        fn row_state_text(&self, visible_row: usize) -> String {
            let line = self.visible_lines[visible_row] as u64;
            self.row_states.get(&line).cloned().unwrap_or_default()
        }

        fn fold_state(&self, visible_row: usize, visible_col: usize) -> FoldState {
            if self.visible_cols[visible_col].0 != 12 {
                return FoldState::None;
            }
            let line = self.visible_lines[visible_row] as u64;
            self.folded_runs
                .get(&line)
                .copied()
                .unwrap_or(FoldState::None)
        }

        fn is_row_selected(&self, _: usize) -> bool {
            false
        }

        fn active_cell(&self) -> Option<(usize, usize)> {
            self.active
        }

        fn viewport(&self) -> ViewportWindow {
            self.viewport
        }

        fn cell_bounds(&self, visible_row: usize, visible_col: usize) -> Option<[f64; 4]> {
            Some([
                visible_col as f64 * 60.0,
                visible_row as f64 * 24.0,
                60.0,
                24.0,
            ])
        }
    }

    #[test]
    fn table_of_50k_lines_exposes_columns_and_cells() {
        let grid = FakeGrid::new(50_000);
        let snap = sync_frame(&grid, MAX_FRAME_CELLS);
        assert_eq!(snap.table_name, "Subtitle lines");
        assert_eq!(snap.row_count, 50_000);
        assert_eq!(snap.column_count, 13);
        assert_eq!(snap.headers[11].title, "CPS");
        assert_eq!(snap.headers[12].title, "Text");
        let last = build_cell(&grid, 49_999, 12).expect("last line cell");
        assert_eq!(last.label, "line 50000");
        assert_eq!(last.description, "50000, Text");
    }

    #[test]
    fn viewport_excludes_rows_under_horizontal_scrollbar() {
        let full = ViewportWindow::from_pixel_metrics(0.0, 240.0, 0.0, 24.0, 1_000);
        assert_eq!(full.visible_rows, 10);
        assert_eq!(full.row_range(), 0..10);

        let with_bar = ViewportWindow::from_pixel_metrics(0.0, 240.0, 24.0, 24.0, 1_000);
        assert_eq!(with_bar.visible_rows, 9);
        assert_eq!(with_bar.row_range(), 0..9);
    }

    #[test]
    fn hidden_columns_leave_table_and_restore() {
        let mut grid = FakeGrid::new(10);
        grid.hide_columns((1 << 1) | (1 << 9) | (1 << 11));
        let snap = sync_frame(&grid, MAX_FRAME_CELLS);
        assert_eq!(snap.column_count, 10);
        assert_eq!(snap.headers[1].title, "Start");
        assert_eq!(snap.headers[9].title, "Text");
        let cell = build_cell(&grid, 0, 9).unwrap();
        assert_eq!(cell.label, "line 1");

        grid.hide_columns(0);
        let restored = sync_frame(&grid, MAX_FRAME_CELLS);
        assert_eq!(restored.column_count, 13);
    }

    #[test]
    fn cells_keep_line_identity_through_filtering() {
        let mut grid = FakeGrid::new(100);
        let before = build_cell(&grid, 20, 12).unwrap();
        assert_eq!(before.key.line, A11yLineKey(21));
        assert_eq!(before.visible_row, 20);

        grid.filter_visible(|id| id >= 15);
        let after = build_cell(&grid, 6, 12).unwrap();
        assert_eq!(after.key, before.key);
        assert_eq!(after.visible_row, 6);
    }

    #[test]
    fn folded_runs_are_expandable_text_cells_only() {
        let mut grid = FakeGrid::new(8);
        grid.folded_runs.insert(4, FoldState::Collapsed);
        assert_eq!(build_cell(&grid, 2, 12).unwrap().fold, FoldState::None);
        assert_eq!(build_cell(&grid, 3, 0).unwrap().fold, FoldState::None);
        assert_eq!(build_cell(&grid, 3, 12).unwrap().fold, FoldState::Collapsed);

        grid.folded_runs.insert(4, FoldState::Expanded);
        grid.row_states.insert(4, "unfolded".into());
        let expanded = build_cell(&grid, 3, 12).unwrap();
        assert_eq!(expanded.fold, FoldState::Expanded);
        assert_eq!(expanded.description, "4, Text, unfolded");
    }

    #[test]
    fn tall_viewport_caps_emitted_cells_and_keeps_active() {
        let mut grid = FakeGrid::new(1_000);
        grid.viewport = ViewportWindow {
            first_row: 100,
            visible_rows: 40,
            total_rows: 1_000,
        };
        grid.active = Some((120, 12));
        let snap = sync_frame(&grid, 256);
        assert_eq!(snap.cells.len(), 256);
        let active_key = snap.active_cell.unwrap();
        assert!(snap.cells.iter().any(|c| c.key == active_key));
    }

    #[test]
    fn rows_next_to_the_viewport_are_sent_once_and_stay_inside_the_table() {
        let mut grid = FakeGrid::new(30);
        let rows = |grid: &FakeGrid, active| {
            let mut cells: Vec<_> = sync_frame(grid, MAX_FRAME_CELLS)
                .cells
                .iter()
                .filter(|cell| cell.visible_col == 12)
                .map(|cell| cell.visible_row)
                .collect();
            assert!(cells.contains(&active));
            let len = cells.len();
            cells.dedup();
            assert_eq!(cells.len(), len);
            (cells[0], cells[len - 1])
        };
        for (first_row, active, expected) in
            [(10, 22, (5, 24)), (0, 3, (0, 14)), (18, 29, (13, 29))]
        {
            grid.viewport = ViewportWindow {
                first_row,
                visible_rows: 10,
                total_rows: 30,
            };
            grid.active = Some((active, 12));
            assert_eq!(rows(&grid, active), expected);
        }
    }

    #[test]
    fn a_screen_reader_can_step_from_the_active_line_after_it_is_scrolled_away() {
        let mut grid = FakeGrid::new(60);
        grid.viewport = ViewportWindow {
            first_row: 40,
            visible_rows: 10,
            total_rows: 60,
        };
        for (active, expected) in [(0, vec![0, 1]), (7, vec![6, 7, 8]), (34, vec![33, 34])] {
            grid.active = Some((active, 12));
            let mut rows: Vec<_> = sync_frame(&grid, MAX_FRAME_CELLS)
                .cells
                .iter()
                .map(|cell| cell.visible_row)
                .filter(|row| *row < 35)
                .collect();
            rows.dedup();
            assert_eq!(rows, expected);
        }
    }
}
