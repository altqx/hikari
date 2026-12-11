use std::collections::{HashMap, HashSet};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, IntoElement, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, prelude::*,
};
use hikari_a11y::core::{
    A11yColumnKey, A11yLineKey, A11yTreeSnapshot, CellKey, DEFAULT_CELL_CACHE_CAPACITY, FoldState,
    LivePoliteness, PendingAnnouncement, ViewportWindow, VirtualTableSource,
};
use hikari_a11y::{
    AnnouncementHost, ControlA11yExt, TextRunsA11y, VirtualTableA11yElement, VirtualTableA11yState,
    capture_tree_from_window,
};

fn activate_a11y(cx: &mut VisualTestContext) {
    cx.simulate_accessibility_activation();
    let _ = cx.refresh();
    cx.run_until_parked();
}

fn capture_tree(cx: &mut VisualTestContext) -> A11yTreeSnapshot {
    let _ = cx.refresh();
    cx.run_until_parked();
    cx.update(|window, _| capture_tree_from_window(window))
        .expect("accessibility must be active")
        .expect("valid GPUI accessibility JSON")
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

#[derive(Clone)]
struct MockGridData {
    visible_lines: Vec<usize>,
    selected_lines: HashSet<u64>,
    active: Option<(usize, usize)>,
    folded_runs: HashMap<u64, FoldState>,
    row_states: HashMap<u64, String>,
    viewport: ViewportWindow,
}

impl MockGridData {
    fn new(total: usize, visible_rows: usize) -> Self {
        Self {
            visible_lines: (1..=total).collect(),
            selected_lines: HashSet::new(),
            active: Some((0, 12)),
            folded_runs: HashMap::new(),
            row_states: HashMap::new(),
            viewport: ViewportWindow {
                first_row: 0,
                visible_rows: visible_rows.min(total),
                total_rows: total,
            },
        }
    }
}

impl VirtualTableSource for MockGridData {
    fn table_name(&self) -> String {
        String::from("Subtitle lines")
    }

    fn row_count(&self) -> usize {
        self.visible_lines.len()
    }

    fn column_count(&self) -> usize {
        ALL_COLS.len()
    }

    fn column_key(&self, visible_col: usize) -> A11yColumnKey {
        A11yColumnKey(ALL_COLS[visible_col].0)
    }

    fn column_title(&self, visible_col: usize) -> String {
        String::from(ALL_COLS[visible_col].1)
    }

    fn line_key(&self, visible_row: usize) -> Option<A11yLineKey> {
        self.visible_lines
            .get(visible_row)
            .map(|&id| A11yLineKey(id as u64))
    }

    fn row_of_line(&self, line: A11yLineKey) -> Option<usize> {
        self.visible_lines
            .iter()
            .position(|&id| id as u64 == line.0)
    }

    fn cell_text(&self, visible_row: usize, visible_col: usize) -> String {
        let line = self.visible_lines[visible_row];
        match visible_col {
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
        if visible_col != 12 {
            return FoldState::None;
        }
        let line = self.visible_lines[visible_row] as u64;
        self.folded_runs
            .get(&line)
            .copied()
            .unwrap_or(FoldState::None)
    }

    fn is_row_selected(&self, visible_row: usize) -> bool {
        let line = self.visible_lines[visible_row] as u64;
        self.selected_lines.contains(&line)
    }

    fn hidden_selected_count(&self) -> usize {
        0
    }

    fn shown_selected_count(&self) -> usize {
        self.selected_lines.len()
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

struct TestShellView {
    focus: FocusHandle,
    a11y_state: Entity<VirtualTableA11yState>,
    announcements: Entity<AnnouncementHost>,
    grid: MockGridData,
    source_queries: usize,
    editor_text: String,
    editor_selection: (usize, usize),
}

impl Render for TestShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let grid_clone = self.grid.clone();
        let active = window.is_a11y_active();
        if active {
            self.source_queries += 1;
        }
        let runs = TextRunsA11y::capture_if_active(
            window,
            || self.editor_text.as_str(),
            Some(self.editor_selection),
            |_| None,
        );

        let mut editor = div().id("edit-box-text").a11y_text_field(
            "Subtitle text",
            self.editor_text.clone(),
            true,
        );
        if let Some(runs) = runs {
            editor = editor.a11y_synthetic_children(move |builder| {
                runs.push(builder);
            });
        }

        div()
            .size_full()
            .child(
                VirtualTableA11yElement::new(
                    "subtitle-grid",
                    self.focus.clone(),
                    self.a11y_state.clone(),
                    move || grid_clone,
                    |_action, _window, _cx| {},
                )
                .child(div().id("grid-canvas")),
            )
            .child(div().id("editor-comment").a11y_checkbox("Comment", true))
            .child(
                div()
                    .id("editor-style")
                    .a11y_combobox("Style", "Default", false),
            )
            .child(div().id("editor-edit-style").a11y_button("Edit style"))
            .child(div().id("editor-cps").a11y_static_text("CPS 5/15"))
            .child(editor)
            .child(self.announcements.read(cx).render_regions())
    }
}

#[gpui::test]
fn virtual_table_emits_bounded_nodes_stable_ids_and_active_descendant(cx: &mut TestAppContext) {
    let mut grid = MockGridData::new(50_000, 10);
    grid.selected_lines.insert(4);
    grid.folded_runs.insert(4, FoldState::Collapsed);
    grid.row_states.insert(4, String::from("folded"));
    grid.active = Some((3, 12));

    let (view, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        TestShellView {
            focus,
            a11y_state: cx.new(|_| VirtualTableA11yState::new()),
            announcements: cx.new(|_| AnnouncementHost::new()),
            grid,
            source_queries: 0,
            editor_text: String::from("Hello\nWorld"),
            editor_selection: (0, 5),
        }
    });

    let _ = cx.refresh();
    cx.run_until_parked();
    let inactive_queries = view.read_with(cx, |v, _| v.source_queries);
    assert_eq!(inactive_queries, 0);
    assert!(cx.update(|w, _| w.debug_a11y_tree_json()).is_none());

    activate_a11y(cx);
    let tree = capture_tree(cx);

    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table node");
    assert_eq!(table.data().row_count, Some(50_000));
    assert_eq!(table.data().column_count, Some(13));
    assert_eq!(tree.gpui_focus().map(|n| n.id()), Some(table.id()));
    assert!(tree.has_node("ColumnHeader", "CPS"));
    assert!(tree.has_node("ColumnHeader", "Text"));

    let cells = tree.nodes_with_role("GridCell");
    assert!(cells.len() <= DEFAULT_CELL_CACHE_CAPACITY);
    assert_eq!(cells.len(), 130);

    let active_cell = cells
        .iter()
        .find(|c| c.name() == Some("line 4"))
        .expect("line 4 text cell");
    assert_eq!(active_cell.data().row_index, Some(3));
    assert_eq!(active_cell.data().column_index, Some(12));
    assert_eq!(active_cell.data().selected, Some(true));
    assert_eq!(active_cell.data().expanded, Some(false));
    assert!(active_cell.supports_action("Expand"));
    assert!(active_cell.supports_action("Focus"));
    let line4_id_before = active_cell.accesskit_id().to_owned();

    let state_active_id = view.read_with(cx, |v, cx| v.a11y_state.read(cx).active_node_id());
    assert_eq!(
        state_active_id.map(|id| id.0.to_string()),
        Some(line4_id_before.clone())
    );

    // Filter out lines 1..=2 so line 4 moves from row 3 to row 1 while keeping its NodeId.
    view.update(cx, |v, cx| {
        v.grid.visible_lines = (3..=50_000).collect();
        v.grid.viewport.total_rows = v.grid.visible_lines.len();
        v.grid.active = Some((1, 12));
        v.grid.folded_runs.insert(4, FoldState::Expanded);
        v.grid.row_states.insert(4, String::from("unfolded"));
        cx.notify();
    });

    let tree_after = capture_tree(cx);
    let cell_after = tree_after
        .nodes_with_role("GridCell")
        .into_iter()
        .find(|c| c.name() == Some("line 4"))
        .expect("line 4 cell after filter");
    assert_eq!(cell_after.accesskit_id(), line4_id_before);
    assert_eq!(cell_after.data().row_index, Some(1));
    assert_eq!(cell_after.data().expanded, Some(true));
    assert!(cell_after.supports_action("Collapse"));
    assert_eq!(cell_after.description(), Some("4, Text, unfolded"));

    let line4_key = CellKey {
        line: A11yLineKey(4),
        column: A11yColumnKey(12),
    };
    let stored_id = view.read_with(cx, |v, cx| v.a11y_state.read(cx).node_id_for(line4_key));
    assert_eq!(stored_id.map(|id| id.0.to_string()), Some(line4_id_before));
}

#[gpui::test]
fn controls_text_runs_and_live_regions_appear_in_tree(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| TestShellView {
        focus: cx.focus_handle(),
        a11y_state: cx.new(|_| VirtualTableA11yState::new()),
        announcements: cx.new(|_| AnnouncementHost::new()),
        grid: MockGridData::new(5, 5),
        source_queries: 0,
        editor_text: String::from("Hello\nWorld"),
        editor_selection: (0, 5),
    });

    activate_a11y(cx);

    cx.update(|window, cx| {
        let host = view.read(cx).announcements.clone();
        host.update(cx, |host, cx| {
            host.announce_if_active(
                window,
                || {
                    Some(PendingAnnouncement {
                        text: String::from("1 selected"),
                        politeness: LivePoliteness::Polite,
                    })
                },
                cx,
            );
        });
    });

    let tree = capture_tree(cx);
    assert!(tree.has_node("CheckBox", "Comment"));
    assert!(tree.has_node("ComboBox", "Style"));
    assert!(tree.has_node("Button", "Edit style"));
    assert!(tree.has_node("Label", "CPS 5/15"));
    assert!(tree.has_node("MultilineTextInput", "Subtitle text"));

    let text_runs = tree.nodes_with_role("TextRun");
    assert_eq!(text_runs.len(), 2);
    assert_eq!(text_runs[0].value(), Some("Hello\n"));
    assert_eq!(text_runs[1].value(), Some("World"));

    let status = tree
        .find_by_role_and_name("Status", "1 selected")
        .expect("polite live region");
    assert_eq!(status.value(), Some("1 selected"));
}
