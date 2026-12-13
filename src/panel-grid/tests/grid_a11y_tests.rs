#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, TestAppContext, VisualTestContext,
    Window, div, px,
};
use gpui_component::Root;
use hikari_a11y::core::{
    A11yLineKey, A11yNodeView, A11yTreeSnapshot, CellKey, DEFAULT_CELL_CACHE_CAPACITY,
    VirtualTableSource,
};
use hikari_a11y::{
    AnnouncementHost, AnnouncementHostHandle, TableA11yAction, capture_tree_from_window,
};
use hikari_ass::load_ass;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, DockWorkspace, FloatingWindowConfig,
    Panel, PanelCatalog, PanelEvent, PanelInfo, PanelState, SideBarFrameState, WorkspaceEnvelope,
    register_catalog_panels,
};
use hikari_document::{Document, Selection, StagedOpen, SubtitleDocument};
use hikari_grid_core::GridColumn;
use hikari_panel_grid::{GridActiveLineEvent, GridPanelView, GridView, PANEL_GRID};
use hikari_shell::{I18nEntity, WorkspaceEntity, WorkspaceHandle, install_shell_globals};
use hikari_subtitle::LineId;

fn load_doc(ass: &str) -> SubtitleDocument {
    Document::new(load_ass(ass.as_bytes()).document)
}

fn generate_doc(count: usize) -> SubtitleDocument {
    let mut script = String::from("[Events]\n");
    for i in 0..count {
        let kind = if i % 10 == 1 { "Comment" } else { "Dialogue" };
        script.push_str(&format!(
            "{kind}: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,line {}\n",
            i + 1
        ));
    }
    load_doc(&script)
}

fn with_generated_run() -> SubtitleDocument {
    let mut script = String::from("[Events]\n");
    for i in 0..8 {
        let effect = if i >= 3 { "fx" } else { "" };
        script.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,{effect},line {}\n",
            i + 1
        ));
    }
    load_doc(&script)
}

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

fn parent_of<'a>(tree: &'a A11yTreeSnapshot, child_id: &str) -> Option<A11yNodeView<'a>> {
    tree.walk()
        .into_iter()
        .find(|node| node.data().children.iter().any(|c| c == child_id))
}

fn find_cell<'a>(table: A11yNodeView<'a>, row: usize, col: usize) -> Option<A11yNodeView<'a>> {
    table.children().find(|n| {
        n.role() == "GridCell"
            && n.data().row_index == Some(row)
            && n.data().column_index == Some(col)
    })
}

fn find_header<'a>(table: A11yNodeView<'a>, col: usize) -> Option<A11yNodeView<'a>> {
    table
        .children()
        .find(|n| n.role() == "ColumnHeader" && n.data().column_index == Some(col))
}

fn focused_cell<'a>(
    tree: &'a A11yTreeSnapshot,
    grid: &Entity<GridView>,
    vcx: &VisualTestContext,
) -> Option<A11yNodeView<'a>> {
    let active_id = grid
        .read_with(vcx, |g, cx| g.a11y_state().read(cx).active_node_id())?
        .0
        .to_string();
    tree.walk()
        .into_iter()
        .find(|n| n.accesskit_id() == active_id)
}

struct GridHarness {
    grid: Entity<GridView>,
    announcements: Entity<AnnouncementHost>,
    width: f32,
    height: f32,
}

impl Render for GridHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(self.width))
            .h(px(self.height))
            .child(self.grid.clone())
            .child(self.announcements.read(cx).render_regions())
    }
}

fn open_grid(
    cx: &mut TestAppContext,
    doc: SubtitleDocument,
    width: f32,
    height: f32,
) -> (
    Entity<GridView>,
    Entity<AnnouncementHost>,
    VisualTestContext,
) {
    cx.update(|cx| {
        install_shell_globals(cx);
    });
    let mut grid_slot = None;
    let mut ann_slot = None;
    let window = cx.add_window(|_window, cx| {
        let announcements = cx.new(|_| AnnouncementHost::new());
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_announcements(announcements.clone());
            view.set_size(width, height);
            view.set_document(doc, None, cx);
            view
        });
        grid_slot = Some(grid.clone());
        ann_slot = Some(announcements.clone());
        GridHarness {
            grid,
            announcements,
            width,
            height,
        }
    });
    let vcx = VisualTestContext::from_window(window.into(), cx);
    (
        grid_slot.expect("grid created"),
        ann_slot.expect("announcements created"),
        vcx,
    )
}

// parity: LineGridA11yTest::isATableOfAllLines
#[gpui::test]
fn is_a_table_of_all_lines(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(50_000), 800.0, 400.0);
    activate_a11y(&mut vcx);

    let tree = capture_tree(&mut vcx);
    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("Subtitle lines table");
    assert_eq!(table.data().row_count, Some(50_000));
    assert_eq!(table.data().column_count, Some(13));
    assert_eq!(find_header(table, 12).and_then(|h| h.name()), Some("Text"));
    assert_eq!(find_header(table, 10).and_then(|h| h.name()), Some("CPS"));

    grid.update(&mut vcx, |g, cx| {
        g.scroll_to_top_row(49_999, cx);
    });
    let bottom_tree = capture_tree(&mut vcx);
    let bottom_table = bottom_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table at bottom");
    let cell = find_cell(bottom_table, 49_999, 12).expect("last line text cell");
    assert_eq!(cell.role(), "GridCell");
    assert_eq!(cell.name(), Some("line 50000"));
}

// parity: LineGridA11yTest::cellsAndTableAreFragmentsOfTheWindow
#[gpui::test]
fn cells_and_table_are_fragments_of_the_window(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(10), 800.0, 400.0);
    activate_a11y(&mut vcx);

    let tree = capture_tree(&mut vcx);
    let root = tree.root();
    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("Subtitle lines table");
    let cell = find_cell(table, 3, 12).expect("row 3 text cell");
    assert_eq!(cell.role(), "GridCell");
    assert_eq!(
        parent_of(&tree, cell.id()).map(|p| p.id()),
        Some(table.id())
    );

    let mut cursor = table;
    let mut steps = 0usize;
    while cursor.id() != root.id() && steps < 16 {
        assert_ne!(cursor.role(), "Window");
        cursor = parent_of(&tree, cursor.id()).expect("table ancestor exists");
        steps += 1;
    }
    assert_eq!(cursor.id(), root.id());
    assert_eq!(root.role(), "Window");

    vcx.update(|window, cx| {
        window.focus(&grid.read(cx).focus_handle(cx), cx);
    });
    vcx.simulate_keystrokes("down");
    vcx.simulate_keystrokes("down");

    assert_eq!(grid.read_with(&vcx, |g, _| g.current_row()), Some(1));
    let focused_tree = capture_tree(&mut vcx);
    let focused_table = focused_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("focused table");
    assert_eq!(
        focused_tree.gpui_focus().map(|n| n.id()),
        Some(focused_table.id())
    );
    let focused =
        focused_cell(&focused_tree, &grid, &vcx).expect("focused cell via active_descendant");
    assert_eq!(focused.role(), "GridCell");
    assert_eq!(focused.data().row_index, Some(1));
    assert_eq!(
        parent_of(&focused_tree, focused.id()).map(|p| p.id()),
        Some(focused_table.id())
    );
}

// parity: LineGridA11yTest::viewportReportsTheShownRows
#[gpui::test]
fn viewport_reports_the_shown_rows(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(1_000), 800.0, 400.0);
    activate_a11y(&mut vcx);
    let _ = capture_tree(&mut vcx);

    let (shown, viewport, row_height, col_count) = grid.read_with(&vcx, |g, _| {
        let shown = g
            .geometry()
            .visible_row_count(0.0, g.viewport_height(), 1_000);
        (shown, g.a11y_viewport(), g.row_height(), g.column_count())
    });
    assert_eq!(col_count, 13);
    assert_eq!(viewport.total_rows, 1_000);
    assert_eq!(viewport.scroll_position(), 0.0);
    assert!(shown > 1 && shown < 1_000);
    assert!((viewport.viewport_fraction() - (shown as f64 / 1_000.0)).abs() < 1e-9);

    grid.update(&mut vcx, |g, cx| {
        g.scroll_to_top_row(500, cx);
    });
    assert!((grid.read_with(&vcx, |g, _| g.a11y_viewport().scroll_position()) - 0.5).abs() < 1e-9);

    vcx.update(|window, cx| {
        grid.update(cx, |g, cx| {
            g.handle_a11y_action(TableA11yAction::ScrollToNormalizedY(0.25), window, cx);
        });
    });
    assert!((grid.read_with(&vcx, |g, _| g.content_y()) - 250.0 * row_height).abs() < 0.01);

    grid.update(&mut vcx, |g, cx| {
        g.set_filter_predicate(Some(Box::new(|l| !l.comment)), cx);
    });
    let filtered_tree = capture_tree(&mut vcx);
    let filtered_table = filtered_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("filtered table");
    assert_eq!(filtered_table.data().row_count, Some(900));
    assert_eq!(
        grid.read_with(&vcx, |g, _| g.a11y_viewport().total_rows),
        900
    );
}

// parity: LineGridA11yTest::viewportLeavesOutTheRowsUnderTheHorizontalBar
#[gpui::test]
fn viewport_leaves_out_the_rows_under_the_horizontal_bar(cx: &mut TestAppContext) {
    let default_geom = hikari_panel_grid::GridGeometry::default();
    let height = default_geom.header_height + 10.0 * default_geom.row_height + 5.0;
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(1_000), 400.0, height);
    activate_a11y(&mut vcx);
    let tree = capture_tree(&mut vcx);

    let (h_shown, viewport) = grid.read_with(&vcx, |g, _| {
        (g.horizontal_scrollbar_shown(), g.a11y_viewport())
    });
    assert!(h_shown);
    assert_eq!(viewport.visible_rows, 10);
    assert!((viewport.viewport_fraction() - (10.0 / 1_000.0)).abs() < 1e-9);

    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table");
    assert!(find_cell(table, 9, 12).is_some());
    assert!(find_cell(table, 10, 12).is_none());
}

// parity: LineGridA11yTest::foldedRunsAreExpandableTextCells
#[gpui::test]
fn folded_runs_are_expandable_text_cells(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, with_generated_run(), 800.0, 400.0);
    activate_a11y(&mut vcx);

    grid.update(&mut vcx, |g, cx| {
        g.set_fold_generated(true, cx);
    });
    let folded_tree = capture_tree(&mut vcx);
    let folded_table = folded_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("folded table");
    assert_eq!(folded_table.data().row_count, Some(4));

    let plain = find_cell(folded_table, 2, 12).expect("plain text cell");
    assert_eq!(plain.data().expanded, None);
    assert!(!plain.supports_action("Expand"));

    let run_number = find_cell(folded_table, 3, 0).expect("run number cell");
    assert_eq!(run_number.data().expanded, None);
    assert!(!run_number.supports_action("Expand"));

    let run_text = find_cell(folded_table, 3, 12).expect("run text cell");
    assert_eq!(run_text.data().expanded, Some(false));
    assert!(run_text.supports_action("Expand"));

    vcx.update(|window, cx| {
        grid.update(cx, |g, cx| {
            g.handle_a11y_action(
                TableA11yAction::SetFoldExpanded {
                    line: A11yLineKey(4),
                    expanded: true,
                },
                window,
                cx,
            );
        });
    });

    let unfolded_tree = capture_tree(&mut vcx);
    let unfolded_table = unfolded_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("unfolded table");
    assert_eq!(unfolded_table.data().row_count, Some(8));

    let expanded_head = find_cell(unfolded_table, 3, 12).expect("expanded run head");
    assert_eq!(expanded_head.data().expanded, Some(true));
    assert!(expanded_head.supports_action("Collapse"));
    assert_eq!(expanded_head.description(), Some("4, Text, unfolded"));

    let follower = find_cell(unfolded_table, 4, 12).expect("run member cell");
    assert_eq!(follower.data().expanded, None);
    assert!(!follower.supports_action("Expand"));
    assert!(!follower.supports_action("Collapse"));
}

// parity: LineGridA11yTest::hiddenColumnsLeaveTheTable
#[gpui::test]
fn hidden_columns_leave_the_table(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(10), 800.0, 400.0);
    activate_a11y(&mut vcx);

    grid.update(&mut vcx, |g, cx| {
        g.set_hidden_columns(1 | 512 | 8192, cx);
    });
    let tree = capture_tree(&mut vcx);
    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table with hidden columns");
    assert_eq!(table.data().column_count, Some(10));
    assert_eq!(find_header(table, 1).and_then(|h| h.name()), Some("Start"));
    assert_eq!(find_header(table, 9).and_then(|h| h.name()), Some("Text"));
    assert_eq!(
        find_cell(table, 0, 9).and_then(|c| c.name()),
        Some("line 1")
    );

    grid.update(&mut vcx, |g, cx| {
        g.set_hidden_columns(0, cx);
    });
    let restored = capture_tree(&mut vcx);
    let restored_table = restored
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("restored table");
    assert_eq!(restored_table.data().column_count, Some(13));
}

// parity: LineGridA11yTest::cellsKeepLineIdentityThroughFiltering
#[gpui::test]
fn cells_keep_line_identity_through_filtering(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    activate_a11y(&mut vcx);

    grid.update(&mut vcx, |g, cx| {
        g.scroll_to_top_row(12, cx);
    });
    let before_tree = capture_tree(&mut vcx);
    let before_table = before_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table before filter");
    let before_cell = find_cell(before_table, 20, 12).expect("line 21 before filter");
    assert_eq!(before_cell.name(), Some("line 21"));
    let before_ak_id = before_cell.accesskit_id().to_owned();

    grid.update(&mut vcx, |g, cx| {
        g.set_filter_predicate(Some(Box::new(|l| !l.comment)), cx);
    });
    let after_tree = capture_tree(&mut vcx);
    let after_table = after_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table after filter");
    let after_cell = find_cell(after_table, 18, 12).expect("line 21 after filter");
    assert_eq!(after_cell.accesskit_id(), before_ak_id);
    assert_eq!(after_cell.data().row_index, Some(18));
    assert_eq!(after_cell.name(), Some("line 21"));
    let line21_key = CellKey {
        line: A11yLineKey(21),
        column: hikari_a11y::core::A11yColumnKey(GridColumn::Text as u16),
    };
    let stored = grid.read_with(&vcx, |g, cx| {
        g.a11y_state().read(cx).node_id_for(line21_key)
    });
    assert_eq!(stored.map(|id| id.0.to_string()), Some(before_ak_id));
}

// parity: LineGridA11yTest::selectionIncludesOnlyShownRowsAndCountsHidden
#[gpui::test]
fn selection_includes_only_shown_rows_and_counts_hidden(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    activate_a11y(&mut vcx);

    let mut selected = BTreeSet::new();
    selected.insert(LineId(2));
    selected.insert(LineId(3));
    grid.update(&mut vcx, |g, cx| {
        g.set_selection(
            Selection {
                active: Some(LineId(3)),
                selected,
                ..Selection::default()
            },
            Some(LineId(2)),
            cx,
        );
    });

    let before_tree = capture_tree(&mut vcx);
    let before_table = before_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table before filter");
    let before_rows: BTreeSet<usize> = before_table
        .children()
        .filter(|n| n.role() == "GridCell" && n.data().selected == Some(true))
        .filter_map(|n| n.data().row_index)
        .collect();
    assert_eq!(before_rows, BTreeSet::from([1, 2]));

    grid.update(&mut vcx, |g, cx| {
        g.set_filter_predicate(Some(Box::new(|l| !l.comment)), cx);
    });

    let after_tree = capture_tree(&mut vcx);
    let after_table = after_tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table after filter");
    let after_rows: BTreeSet<usize> = after_table
        .children()
        .filter(|n| n.role() == "GridCell" && n.data().selected == Some(true))
        .filter_map(|n| n.data().row_index)
        .collect();
    assert_eq!(after_rows, BTreeSet::from([1]));
    assert_eq!(grid.read_with(&vcx, |g, _| g.selected_count()), 2);
    assert_eq!(grid.read_with(&vcx, |g, _| g.shown_selected_count()), 1);
    assert_eq!(grid.read_with(&vcx, |g, _| g.hidden_selected_count()), 1);
}

// parity: LineGridA11yTest::cellCacheIsBounded
#[gpui::test]
fn cell_cache_is_bounded(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(1_000), 800.0, 400.0);
    let state = grid.read_with(&vcx, |g, _| g.a11y_state().clone());

    let first_key = vcx.update(|_, cx| {
        let mut cache = hikari_a11y::core::VirtualTableCache::new(DEFAULT_CELL_CACHE_CAPACITY);
        grid.update(cx, |g, cx| {
            let source = g.a11y_source(cx);
            let first = cache
                .get_or_build(&source, 0, 12, None)
                .expect("first cell")
                .key;
            for row in 1..1_000 {
                assert!(cache.get_or_build(&source, row, 12, None).is_some());
            }
            assert_eq!(cache.created_count(), 1_000);
            assert_eq!(cache.len(), DEFAULT_CELL_CACHE_CAPACITY);
            assert!(!cache.contains(first));
            first
        })
    });
    assert_eq!(first_key.line, A11yLineKey(1));

    activate_a11y(&mut vcx);
    let tree = capture_tree(&mut vcx);
    let emitted = tree.nodes_with_role("GridCell").len();
    assert!(emitted > 0 && emitted <= DEFAULT_CELL_CACHE_CAPACITY);
    assert!(state.read_with(&vcx, |s, _| s.cache().len()) <= DEFAULT_CELL_CACHE_CAPACITY);
}

// parity: LineGridA11yTest::theCurrentCellOutlivesTheCache
#[gpui::test]
fn the_current_cell_outlives_the_cache(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(1_000), 800.0, 400.0);
    grid.update(&mut vcx, |g, cx| {
        g.set_selection(Selection::single(LineId(500)), Some(LineId(500)), cx);
    });

    vcx.update(|_, cx| {
        let mut cache = hikari_a11y::core::VirtualTableCache::new(DEFAULT_CELL_CACHE_CAPACITY);
        grid.update(cx, |g, cx| {
            let col = g.current_column();
            let source = g.a11y_source(cx);
            let active_key = CellKey {
                line: source.line_key(499).expect("line 500"),
                column: source.column_key(col),
            };
            assert_eq!(
                cache
                    .get_or_build(&source, 499, col, Some(active_key))
                    .expect("current cell")
                    .key,
                active_key
            );
            for row in 0..1_000 {
                let probe_col = if row == 499 { 0 } else { col };
                assert!(
                    cache
                        .get_or_build(&source, row, probe_col, Some(active_key))
                        .is_some()
                );
            }
            assert!(cache.contains(active_key));
            assert_eq!(
                cache.get_cached(active_key).map(|c| c.label.as_str()),
                Some("line 500")
            );
        });
    });

    activate_a11y(&mut vcx);
    grid.update(&mut vcx, |g, cx| {
        g.scroll_to_top_row(0, cx);
    });
    let tree = capture_tree(&mut vcx);
    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("table");
    let pinned = find_cell(table, 499, GridColumn::Text as usize)
        .expect("pinned current cell stays emitted while scrolled to row 0");
    assert_eq!(pinned.name(), Some("line 500"));
}

// parity: LineGridA11yTest::announcesTheCellFirstAndCountsOnlyWhenTheyChange
#[gpui::test]
fn announces_the_cell_first_and_counts_only_when_they_change(cx: &mut TestAppContext) {
    let (grid, announcements, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    activate_a11y(&mut vcx);

    vcx.update(|window, cx| {
        window.focus(&grid.read(cx).focus_handle(cx), cx);
    });
    let _ = capture_tree(&mut vcx);
    assert_eq!(
        announcements.read_with(&vcx, |h, _| h.polite_generation()),
        0
    );

    type AnnouncedCellLog = Rc<RefCell<Vec<(Option<CellKey>, String)>>>;
    let announced_with_active_cell: AnnouncedCellLog = Rc::new(RefCell::new(Vec::new()));
    let observed = announced_with_active_cell.clone();
    let grid_for_obs = grid.clone();
    let _obs = vcx.update(|_, cx| {
        cx.observe(&announcements, move |host, cx| {
            let text = host
                .read(cx)
                .last_polite()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let active = grid_for_obs
                .read(cx)
                .a11y_state()
                .read(cx)
                .active_cell_key();
            observed.borrow_mut().push((active, text));
        })
    });

    grid.update(&mut vcx, |g, cx| {
        g.set_selection(Selection::single(LineId(5)), Some(LineId(5)), cx);
    });

    let after_first = capture_tree(&mut vcx);
    assert_eq!(
        focused_cell(&after_first, &grid, &vcx).and_then(|n| n.name()),
        Some("line 5")
    );
    assert_eq!(
        announcements.read_with(&vcx, |h, _| h.polite_generation()),
        1
    );
    let status = after_first
        .nodes_with_role("Status")
        .into_iter()
        .find(|n| n.name() == Some("1 selected"))
        .expect("polite live region announced 1 selected");
    assert_eq!(status.value(), Some("1 selected"));

    let mut same_count_selected = BTreeSet::new();
    same_count_selected.insert(LineId(5));
    grid.update(&mut vcx, |g, cx| {
        g.set_selection(
            Selection {
                active: Some(LineId(6)),
                selected: same_count_selected,
                ..Selection::default()
            },
            Some(LineId(5)),
            cx,
        );
    });

    let after_second = capture_tree(&mut vcx);
    assert_eq!(
        focused_cell(&after_second, &grid, &vcx).and_then(|n| n.name()),
        Some("line 6")
    );
    assert_eq!(
        announcements.read_with(&vcx, |h, _| h.polite_generation()),
        1
    );
    assert_eq!(
        *announced_with_active_cell.borrow(),
        vec![(
            Some(CellKey {
                line: A11yLineKey(5),
                column: hikari_a11y::core::A11yColumnKey(GridColumn::Text as u16),
            }),
            String::from("1 selected"),
        )]
    );
}

// parity: LineGridA11yTest::keyboardNavigationRequestsActiveLines
#[gpui::test]
fn keyboard_navigation_requests_active_lines(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    let requested: Rc<RefCell<Vec<LineId>>> = Rc::new(RefCell::new(Vec::new()));
    let requested_cb = requested.clone();
    let _sub = vcx.update(|window, cx| {
        window.focus(&grid.read(cx).focus_handle(cx), cx);
        cx.subscribe(&grid, move |_, ev: &GridActiveLineEvent, _| {
            if !ev.fallback {
                requested_cb.borrow_mut().push(ev.line_id);
            }
        })
    });

    vcx.simulate_keystrokes("down");
    vcx.simulate_keystrokes("down");
    vcx.simulate_keystrokes("end");

    assert_eq!(*requested.borrow(), vec![LineId(1), LineId(2), LineId(100)]);
    assert_eq!(grid.read_with(&vcx, |g, _| g.current_row()), Some(99));
    assert!(grid.read_with(&vcx, |g, _| g.content_y()) > 0.0);
}

// parity: LineGridA11yTest::hiddenCurrentLineMovesToTheNearestShownRow
#[gpui::test]
fn hidden_current_line_moves_to_the_nearest_shown_row(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    let fallbacks: Rc<RefCell<Vec<LineId>>> = Rc::new(RefCell::new(Vec::new()));
    let fallbacks_cb = fallbacks.clone();
    let _sub = vcx.update(|_, cx| {
        cx.subscribe(&grid, move |_, ev: &GridActiveLineEvent, _| {
            if ev.fallback {
                fallbacks_cb.borrow_mut().push(ev.line_id);
            }
        })
    });

    grid.update(&mut vcx, |g, cx| {
        g.set_selection(Selection::single(LineId(12)), Some(LineId(12)), cx);
        g.set_filter_predicate(Some(Box::new(|l| !l.comment)), cx);
    });

    let (active, contains_hidden, hidden_count) = grid.read_with(&vcx, |g, _| {
        let sel = g.model.selection();
        (
            sel.active,
            sel.selected.contains(&LineId(12)),
            g.hidden_selected_count(),
        )
    });
    assert_eq!(active, Some(LineId(13)));
    assert!(contains_hidden);
    assert_eq!(hidden_count, 1);
    assert_eq!(*fallbacks.borrow(), vec![LineId(13)]);
}

struct StubAudioPanel {
    title: SharedString,
    focus: FocusHandle,
}

impl StubAudioPanel {
    fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            title: SharedString::from("Audio"),
            focus: cx.focus_handle(),
        })
    }
}

impl EventEmitter<PanelEvent> for StubAudioPanel {}

impl Focusable for StubAudioPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for StubAudioPanel {
    fn panel_name(&self) -> &'static str {
        "audio"
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new("audio");
        state.info = PanelInfo::panel(serde_json::Value::Null);
        state
    }
}

impl Panel for StubAudioPanel {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }
}

impl Render for StubAudioPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.title.clone())
    }
}

// parity: ShellTest::dockingControlsAndTheGridAreAccessible
#[gpui::test]
async fn docking_controls_and_the_grid_are_accessible(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        install_shell_globals(cx);
    });

    let episode_bytes = b"[Events]\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First line\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Second line\n";

    let mut ws_slot = None;
    let mut grid_panel_slot = None;
    let window = cx.add_window(|window, cx| {
        let announcements = cx.new(|_| AnnouncementHost::new());
        cx.set_global(AnnouncementHostHandle(announcements));

        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |ws, cx| {
            let _ = ws
                .activate_staged(
                    StagedOpen {
                        path: PathBuf::from("episode.ass"),
                        loaded: load_ass(episode_bytes),
                        file_bytes: episode_bytes.to_vec(),
                        replaces: None,
                    },
                    cx,
                )
                .expect("stage episode.ass");
        });
        cx.set_global(WorkspaceHandle(workspace));

        let i18n = cx.new(|_| I18nEntity::bundled());
        let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
        let audio_panel = StubAudioPanel::new(cx);

        let catalog = PanelCatalog::new();
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::core_panel(PANEL_GRID, "Grid"),
            grid_panel.clone(),
        ));
        catalog.insert(DockPanelEntry::new(
            DockPanelMeta::new("audio", "Audio"),
            audio_panel.clone(),
        ));
        register_catalog_panels(&catalog, |_, _, _, _| None, cx);

        let sidebars = SideBarFrameState::with_defaults(&[], &[], 1200.0);
        let dock_ws = cx.new(|cx| {
            let grid_entry = catalog.get(PANEL_GRID).expect("grid panel");
            let audio_entry = catalog.get("audio").expect("audio panel");
            let translation = WorkspaceEnvelope::new("translation", Default::default());
            DockWorkspace::new(
                "grid-dock-a11y",
                catalog,
                1,
                move |dock_area, window, cx| {
                    dock_area.update(cx, |area, cx| {
                        area.add_panel_view(
                            grid_entry.panel_view(),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        );
                        area.add_panel_view(
                            audio_entry.panel_view(),
                            DockPlacement::Left,
                            None,
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("default", dock_area.read(cx).dump(cx))
                },
                translation,
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        let grid_desc = grid_panel.read(cx).accessible_description(cx);
        dock_ws.update(cx, |ws, cx| {
            ws.set_panel_description(PANEL_GRID, grid_desc, cx);
        });

        ws_slot = Some(dock_ws.clone());
        grid_panel_slot = Some(grid_panel);
        Root::new(dock_ws, window, cx)
    });

    let ws = ws_slot.expect("dock workspace");
    let _grid_panel = grid_panel_slot.expect("grid panel");
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    activate_a11y(&mut vcx);

    let tree = capture_tree(&mut vcx);
    let grid_pane = tree
        .find_by_role_and_name("Pane", "Grid")
        .expect("Grid Pane");
    assert_eq!(grid_pane.description(), Some("Editing: episode.ass"));

    let table = tree
        .find_by_role_and_name("Table", "Subtitle lines")
        .expect("Subtitle lines Table");
    assert_eq!(table.data().row_count, Some(2));
    let mut ancestor = parent_of(&tree, table.id());
    while let Some(node) = ancestor {
        if node.role() == "Pane" {
            break;
        }
        ancestor = parent_of(&tree, node.id());
    }
    assert_eq!(ancestor.map(|n| n.id()), Some(grid_pane.id()));

    let audio_bar = tree
        .find_by_role_and_name("TitleBar", "Audio")
        .expect("Audio TitleBar");
    let audio_options = audio_bar
        .children()
        .find(|n| {
            n.role() == "Button"
                && n.name() == Some("More options")
                && n.description() == Some("Audio")
        })
        .expect("Audio More options button");
    assert_eq!(audio_options.data().expanded, Some(false));
    assert!(audio_options.supports_action("Expand"));
    assert!(!tree.has_node("Button", "Float Audio"));
    assert!(!tree.has_node("Button", "Close Audio"));

    ws.update(&mut vcx, |ws, cx| {
        ws.set_open_menu_panel(Some(String::from("audio")), cx);
    });
    let open_tree = capture_tree(&mut vcx);
    let open_options = open_tree
        .find_by_role_and_name("TitleBar", "Audio")
        .expect("Audio TitleBar while menu open")
        .children()
        .find(|n| n.role() == "Button" && n.name() == Some("More options"))
        .expect("More options while open");
    assert_eq!(open_options.data().expanded, Some(true));
    assert!(open_options.supports_action("Collapse"));

    ws.update(&mut vcx, |ws, cx| {
        ws.set_open_menu_panel(None, cx);
    });

    let floating_task =
        vcx.update(|window, cx| DockWorkspace::tear_out_panel(&ws, "audio", window, cx));
    vcx.run_until_parked();
    let audio_window = floating_task.await.expect("float audio panel");

    let mut float_vcx = VisualTestContext::from_window(audio_window, cx);
    activate_a11y(&mut float_vcx);
    let float_tree = capture_tree(&mut float_vcx);
    assert!(float_tree.has_node("TitleBar", "Audio"));
    assert!(float_tree.has_node("Button", "Dock"));

    vcx.update(|window, cx| {
        DockWorkspace::dock_back_panel(&ws, "audio", window, cx).expect("dock back audio");
    });
    let docked_tree = capture_tree(&mut vcx);
    assert!(docked_tree.has_node("TitleBar", "Audio"));
}

#[gpui::test]
fn inactive_a11y_skips_virtual_table_sync_and_strings(cx: &mut TestAppContext) {
    let (grid, _, mut vcx) = open_grid(cx, generate_doc(100), 800.0, 400.0);
    for _ in 0..5 {
        let _ = vcx.refresh();
        vcx.run_until_parked();
    }
    let state = grid.read_with(&vcx, |g, _| {
        assert!(!g.has_a11y_strings());
        g.a11y_state().clone()
    });
    assert_eq!(state.read_with(&vcx, |s, _| s.cache().created_count()), 0);
    assert_eq!(state.read_with(&vcx, |s, _| s.last_emitted_cell_count()), 0);
    assert_eq!(state.read_with(&vcx, |s, _| s.active_cell_key()), None);
}

struct LiveProbeWindow {
    dock: Entity<DockWorkspace>,
    announcements: Entity<AnnouncementHost>,
}

impl Render for LiveProbeWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(self.dock.clone())
            .child(self.announcements.read(cx).render_regions())
    }
}

#[test]
#[ignore]
fn live_grid_dock_window_for_screen_reader_probe() {
    let duration_ms: u64 = std::env::var("HIKARI_A11Y_PROBE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5_000);

    let mut script = String::from("[Events]\n");
    for i in 0..20 {
        let effect = if (3..8).contains(&i) { "fx" } else { "" };
        script.push_str(&format!(
            "Dialogue: 0,0:00:{i:02}.00,0:00:{:02}.00,Default,Actor,0,0,0,{effect},line {}\n",
            i + 1,
            i + 1
        ));
    }
    let bytes = script.into_bytes();

    gpui_platform::application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        install_shell_globals(cx);

        let bounds = gpui::Bounds::centered(None, gpui::size(px(1000.0), px(600.0)), cx);
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("HikariSub A11y Probe".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        cx.open_window(options, move |window, cx| {
            let announcements = cx.new(|_| AnnouncementHost::new());
            cx.set_global(AnnouncementHostHandle(announcements.clone()));

            let workspace = cx.new(|_| WorkspaceEntity::new());
            workspace.update(cx, |ws, cx| {
                let _ = ws
                    .activate_staged(
                        StagedOpen {
                            path: PathBuf::from("episode.ass"),
                            loaded: load_ass(&bytes),
                            file_bytes: bytes,
                            replaces: None,
                        },
                        cx,
                    )
                    .expect("stage episode.ass");
            });
            cx.set_global(WorkspaceHandle(workspace));

            let i18n = cx.new(|_| I18nEntity::bundled());
            let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
            let grid = grid_panel.read(cx).grid().clone();
            grid.update(cx, |g, cx| {
                g.set_fold_generated(true, cx);
                g.set_selection(Selection::single(LineId(2)), Some(LineId(2)), cx);
            });
            window.focus(&grid.read(cx).focus_handle(cx), cx);

            let audio_panel = StubAudioPanel::new(cx);
            let catalog = PanelCatalog::new();
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::core_panel(PANEL_GRID, "Grid"),
                grid_panel.clone(),
            ));
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new("audio", "Audio"),
                audio_panel,
            ));
            register_catalog_panels(&catalog, |_, _, _, _| None, cx);

            let sidebars = SideBarFrameState::with_defaults(&[], &[], 1000.0);
            let dock = cx.new(|cx| {
                let grid_entry = catalog.get(PANEL_GRID).expect("grid panel");
                let audio_entry = catalog.get("audio").expect("audio panel");
                let translation = WorkspaceEnvelope::new("translation", Default::default());
                DockWorkspace::new(
                    "a11y-live-probe",
                    catalog,
                    1,
                    move |dock_area, window, cx| {
                        dock_area.update(cx, |area, cx| {
                            area.add_panel_view(
                                grid_entry.panel_view(),
                                DockPlacement::Center,
                                None,
                                window,
                                cx,
                            );
                            area.add_panel_view(
                                audio_entry.panel_view(),
                                DockPlacement::Left,
                                None,
                                window,
                                cx,
                            );
                        });
                        WorkspaceEnvelope::new("default", dock_area.read(cx).dump(cx))
                    },
                    translation,
                    sidebars,
                    FloatingWindowConfig::default(),
                    window,
                    cx,
                )
            });
            let desc = grid_panel.read(cx).accessible_description(cx);
            dock.update(cx, |ws, cx| {
                ws.set_panel_description(PANEL_GRID, desc, cx);
            });

            let probe = cx.new(|_| LiveProbeWindow {
                dock,
                announcements: announcements.clone(),
            });
            cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(duration_ms))
                    .await;
                cx.update(|cx| cx.quit());
            })
            .detach();
            cx.new(|cx| Root::new(probe, window, cx))
        })
        .detach();
        cx.activate(true);
    });
}
