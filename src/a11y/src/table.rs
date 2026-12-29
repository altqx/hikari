use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Div, Element, ElementId, Entity, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels, Position,
    RenderOnce, Stateful, StatefulInteractiveElement, Style, Window, accesskit, div, px,
};
use hikari_a11y_core::{
    A11yColumnKey, A11yLineKey, CellKey, DEFAULT_CELL_CACHE_CAPACITY, FoldState,
    GridAnnouncementTracker, TableFrameSnapshot, VirtualTableCache, VirtualTableSource,
};

/// Accessibility action routed from an assistive technology client back to a virtual table.
#[derive(Clone, Debug, PartialEq)]
pub enum TableA11yAction {
    FocusCell {
        line: A11yLineKey,
        column: A11yColumnKey,
    },
    ScrollCellIntoView {
        line: A11yLineKey,
        column: A11yColumnKey,
    },
    SetRowSelected {
        line: A11yLineKey,
        selected: bool,
    },
    SetFoldExpanded {
        line: A11yLineKey,
        expanded: bool,
    },
    ScrollToNormalizedY(f64),
}

/// Persistent per-table accessibility bridge state held by a virtual table view (e.g. the Grid).
///
/// Allocates nothing until accessibility becomes active on the window.
pub struct VirtualTableA11yState {
    cache: VirtualTableCache,
    announcements: GridAnnouncementTracker,
    active_cell: Option<CellKey>,
    active_node_id: Option<accesskit::NodeId>,
    emitted_node_ids: HashMap<CellKey, accesskit::NodeId>,
}

impl Default for VirtualTableA11yState {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualTableA11yState {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CELL_CACHE_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            cache: VirtualTableCache::new(capacity),
            announcements: GridAnnouncementTracker::new(),
            active_cell: None,
            active_node_id: None,
            emitted_node_ids: HashMap::new(),
        }
    }

    pub fn cache(&self) -> &VirtualTableCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut VirtualTableCache {
        &mut self.cache
    }

    pub fn announcements_mut(&mut self) -> &mut GridAnnouncementTracker {
        &mut self.announcements
    }

    pub fn active_cell_key(&self) -> Option<CellKey> {
        self.active_cell
    }

    pub fn active_node_id(&self) -> Option<accesskit::NodeId> {
        self.active_node_id
    }

    pub fn node_id_for(&self, key: CellKey) -> Option<accesskit::NodeId> {
        self.emitted_node_ids.get(&key).copied()
    }

    pub fn last_emitted_cell_count(&self) -> usize {
        self.emitted_node_ids.len()
    }
}

struct EmittedCellBinding {
    key: CellKey,
    selected: bool,
    fold: FoldState,
    node_id: accesskit::NodeId,
}

#[derive(Default)]
struct EmittedFrameBindings {
    active_cell: Option<CellKey>,
    active_node_id: Option<accesskit::NodeId>,
    cells: Vec<EmittedCellBinding>,
}

type TableActionHandler = Rc<dyn Fn(TableA11yAction, &mut Window, &mut App)>;

struct TableActionBinder {
    state: Entity<VirtualTableA11yState>,
    bindings: Rc<RefCell<EmittedFrameBindings>>,
    on_action: TableActionHandler,
}

impl Element for TableActionBinder {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        style.size.width = px(0.0).into();
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let emitted = self.bindings.borrow();
        self.state.update(cx, |state, _| {
            state.active_cell = emitted.active_cell;
            state.active_node_id = emitted.active_node_id;
            state.emitted_node_ids.clear();
            for cell in &emitted.cells {
                state.emitted_node_ids.insert(cell.key, cell.node_id);
            }
        });

        for cell in &emitted.cells {
            let key = cell.key;
            let on_focus = self.on_action.clone();
            window.on_a11y_action(cell.node_id, accesskit::Action::Focus, move |_, w, cx| {
                on_focus(
                    TableA11yAction::FocusCell {
                        line: key.line,
                        column: key.column,
                    },
                    w,
                    cx,
                );
            });

            let on_scroll = self.on_action.clone();
            window.on_a11y_action(
                cell.node_id,
                accesskit::Action::ScrollIntoView,
                move |_, w, cx| {
                    on_scroll(
                        TableA11yAction::ScrollCellIntoView {
                            line: key.line,
                            column: key.column,
                        },
                        w,
                        cx,
                    );
                },
            );

            let on_click = self.on_action.clone();
            let selected = !cell.selected;
            window.on_a11y_action(cell.node_id, accesskit::Action::Click, move |_, w, cx| {
                on_click(
                    TableA11yAction::SetRowSelected {
                        line: key.line,
                        selected,
                    },
                    w,
                    cx,
                );
            });

            match cell.fold {
                FoldState::Collapsed => {
                    let on_expand = self.on_action.clone();
                    window.on_a11y_action(
                        cell.node_id,
                        accesskit::Action::Expand,
                        move |_, w, cx| {
                            on_expand(
                                TableA11yAction::SetFoldExpanded {
                                    line: key.line,
                                    expanded: true,
                                },
                                w,
                                cx,
                            );
                        },
                    );
                }
                FoldState::Expanded => {
                    let on_collapse = self.on_action.clone();
                    window.on_a11y_action(
                        cell.node_id,
                        accesskit::Action::Collapse,
                        move |_, w, cx| {
                            on_collapse(
                                TableA11yAction::SetFoldExpanded {
                                    line: key.line,
                                    expanded: false,
                                },
                                w,
                                cx,
                            );
                        },
                    );
                }
                FoldState::None => {}
            }
        }
    }
}

/// Attaches virtual-table accessibility nodes, `active_descendant`, and action dispatch to `element`.
///
/// Zero-allocation fast path: returns `element` untouched when `!window.is_a11y_active()`.
#[inline]
pub fn attach_virtual_table_a11y<S, F, A>(
    element: Stateful<Div>,
    window: &Window,
    cx: &mut App,
    state: Entity<VirtualTableA11yState>,
    build_source: F,
    on_action: A,
) -> Stateful<Div>
where
    S: VirtualTableSource,
    F: FnOnce() -> S,
    A: Fn(TableA11yAction, &mut Window, &mut App) + 'static,
{
    if !window.is_a11y_active() {
        return element;
    }

    let source = build_source();
    let snapshot = state.update(cx, |state, _| state.cache.sync_frame(&source));
    let scale = f64::from(window.scale_factor());
    let bindings = Rc::new(RefCell::new(EmittedFrameBindings::default()));
    let bindings_for_synth = bindings.clone();
    let on_action: TableActionHandler = Rc::new(on_action);

    let table_name = snapshot.table_name.clone();
    let row_count = snapshot.row_count;
    let column_count = snapshot.column_count;

    element
        .role(accesskit::Role::Grid)
        .aria_label(table_name)
        .aria_row_count(row_count)
        .aria_column_count(column_count)
        .a11y_synthetic_children(move |builder| {
            emit_table_snapshot(&snapshot, scale, builder, &bindings_for_synth);
        })
        .child(TableActionBinder {
            state,
            bindings,
            on_action,
        })
}

fn emit_table_snapshot(
    snapshot: &TableFrameSnapshot,
    scale: f64,
    builder: &mut gpui::A11ySubtreeBuilder,
    out_bindings: &RefCell<EmittedFrameBindings>,
) {
    builder.parent_node().set_multiselectable();

    for header in &snapshot.headers {
        let id = builder.synthetic_node_id(("hikari-grid-header", header.key.0));
        let mut node = accesskit::Node::new(accesskit::Role::ColumnHeader);
        node.set_label(header.title.as_str());
        node.set_column_index(header.visible_col);
        if let Some(bounds) = header.bounds {
            node.set_bounds(physical_rect(bounds, scale));
        }
        builder.push_child(id, node);
    }

    let mut emitted = out_bindings.borrow_mut();
    emitted.active_cell = snapshot.active_cell;
    emitted.active_node_id = None;
    emitted.cells.clear();
    emitted.cells.reserve(snapshot.cells.len());

    for cell in &snapshot.cells {
        let id =
            builder.synthetic_node_id(("hikari-grid-cell", cell.key.line.0, cell.key.column.0));
        // GridCell exposes ISelectionItemProvider on Windows UIA and AtspiRole::TableCell on Linux.
        let mut node = accesskit::Node::new(accesskit::Role::GridCell);
        node.set_label(cell.label.as_str());
        node.set_description(cell.description.as_str());
        node.set_row_index(cell.visible_row);
        node.set_column_index(cell.visible_col);
        node.set_row_index_text((cell.visible_row + 1).to_string());
        node.set_column_index_text((cell.visible_col + 1).to_string());
        node.set_position_in_set(cell.visible_row);
        node.set_size_of_set(snapshot.row_count);
        node.set_selected(cell.selected);
        node.set_read_only();
        node.add_action(accesskit::Action::Click);
        node.add_action(accesskit::Action::Focus);
        node.add_action(accesskit::Action::ScrollIntoView);
        match cell.fold {
            FoldState::Collapsed => {
                node.set_expanded(false);
                node.add_action(accesskit::Action::Expand);
            }
            FoldState::Expanded => {
                node.set_expanded(true);
                node.add_action(accesskit::Action::Collapse);
            }
            FoldState::None => {}
        }
        if let Some(bounds) = cell.bounds {
            node.set_bounds(physical_rect(bounds, scale));
        }
        if builder.push_child(id, node) {
            if snapshot.active_cell == Some(cell.key) {
                emitted.active_node_id = Some(id);
            }
            emitted.cells.push(EmittedCellBinding {
                key: cell.key,
                selected: cell.selected,
                fold: cell.fold,
                node_id: id,
            });
        }
    }

    if let Some(active_id) = emitted.active_node_id {
        builder.parent_node().set_active_descendant(active_id);
    }
}

fn physical_rect([x, y, w, h]: [f64; 4], scale: f64) -> accesskit::Rect {
    accesskit::Rect {
        x0: x * scale,
        y0: y * scale,
        x1: (x + w) * scale,
        y1: (y + h) * scale,
    }
}

/// Focus-tracked container element that exposes a virtual table to assistive technology
/// when accessibility is active and renders with zero a11y overhead when inactive.
#[derive(IntoElement)]
pub struct VirtualTableA11yElement<S, F, A>
where
    S: VirtualTableSource + 'static,
    F: FnOnce() -> S + 'static,
    A: Fn(TableA11yAction, &mut Window, &mut App) + 'static,
{
    id: ElementId,
    focus_handle: FocusHandle,
    state: Entity<VirtualTableA11yState>,
    build_source: F,
    on_action: A,
    child: Option<AnyElement>,
}

impl<S, F, A> VirtualTableA11yElement<S, F, A>
where
    S: VirtualTableSource + 'static,
    F: FnOnce() -> S + 'static,
    A: Fn(TableA11yAction, &mut Window, &mut App) + 'static,
{
    pub fn new(
        id: impl Into<ElementId>,
        focus_handle: FocusHandle,
        state: Entity<VirtualTableA11yState>,
        build_source: F,
        on_action: A,
    ) -> Self {
        Self {
            id: id.into(),
            focus_handle,
            state,
            build_source,
            on_action,
            child: None,
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }
}

impl<S, F, A> RenderOnce for VirtualTableA11yElement<S, F, A>
where
    S: VirtualTableSource + 'static,
    F: FnOnce() -> S + 'static,
    A: Fn(TableA11yAction, &mut Window, &mut App) + 'static,
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut container = div().id(self.id).track_focus(&self.focus_handle);
        if let Some(child) = self.child {
            container = container.child(child);
        }
        attach_virtual_table_a11y(
            container,
            window,
            cx,
            self.state,
            self.build_source,
            self.on_action,
        )
    }
}
