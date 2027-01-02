use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Render, RenderOnce, SharedString, Styled as _, Subscription,
    Task, WeakEntity, Window, accesskit, canvas, div, list, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::{AgentController, ThreadListItem};
use hikari_ai::thread::{ThreadFilter, ThreadKind, ThreadSearchHit};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ScrollBar, TextField, ToolButton, follow_rows, theme_icon};
use hikari_shell::{
    ContextMenuSpec, EmptyStateView, LayoutDirection, LocaleDirectionExt as _, MenuItem,
    active_theme, colour_to_rgba, panel_padding_px, program_direction, show_context_menu,
};
use hikari_theme::{Colour, Roles, ThemeMetrics, TypeRole, UiFontStyled as _};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

use super::AgentPanelView;
use crate::direction::flow_row;
use crate::settings_page::now_ms;
use crate::widgets::hairline;
use crate::{tr_cx, tr_fmt_cx};

const RAIL_OVERSCAN_PX: f32 = 200.0;
const RAIL_ROW_HEIGHT_PX: f32 = 46.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThreadScope {
    #[default]
    Project,
    Global,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThreadStatusFilter {
    #[default]
    All,
    Running,
    NeedsAttention,
    Pinned,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ThreadDay {
    Project,
    Today,
    Yesterday,
    Date(String),
}

fn thread_day(thread: &ThreadListItem, now_ms: i64, zone: &TimeZone) -> ThreadDay {
    if thread.in_active_project {
        ThreadDay::Project
    } else {
        local_day(thread.updated_ms, now_ms, zone)
    }
}

fn local_day(updated_ms: i64, now_ms: i64, zone: &TimeZone) -> ThreadDay {
    let updated = local_date(updated_ms, zone);
    match (local_date(now_ms, zone) - updated).get_days() {
        0 => ThreadDay::Today,
        1 => ThreadDay::Yesterday,
        _ => ThreadDay::Date(updated.to_string()),
    }
}

fn local_date(ms: i64, zone: &TimeZone) -> Date {
    Timestamp::from_millisecond(ms)
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .to_zoned_datetime(zone.clone())
        .date()
}

pub(super) fn kind_label_id(kind: ThreadKind) -> &'static str {
    match kind {
        ThreadKind::Chat => "agent-kind-chat",
        ThreadKind::Honya => "agent-kind-honya",
        ThreadKind::Typeset => "agent-kind-typeset",
        ThreadKind::Swarm => "agent-kind-swarm",
    }
}

#[derive(IntoElement)]
pub(super) struct Chip {
    text: SharedString,
    tint: Colour,
}

pub(super) fn chip(text: SharedString, tint: Colour) -> Chip {
    Chip { text, tint }
}

impl RenderOnce for Chip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { text, tint } = self;
        div()
            .flex_none()
            .px(px(4.0))
            .py(px(1.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(colour_to_rgba(tint))
            .type_role(TypeRole::CAPTION, cx)
            .font_features(crate::widgets::tnum())
            .text_color(colour_to_rgba(tint))
            .whitespace_nowrap()
            .child(text)
    }
}

fn state_chip(thread: &ThreadListItem, roles: &Roles, cx: &App) -> Option<AnyElement> {
    if thread.needs_approval {
        return Some(chip(tr_cx(cx, "agent-needs-you"), roles.warning()).into_any_element());
    }
    let (id, tint) = match thread.state.as_str() {
        "" => return None,
        "running" => ("agent-running-b51b4dc1", roles.accent()),
        "cap" => ("agent-at-cap", roles.warning()),
        _ => ("agent-full-access", roles.danger()),
    };
    Some(chip(tr_cx(cx, id), tint).into_any_element())
}

#[derive(Debug, Clone, PartialEq)]
enum RailRow {
    SectionHeader {
        label: SharedString,
        count: usize,
        group_id: Option<String>,
        collapsed: bool,
        tucked: bool,
    },
    Thread {
        item: Box<ThreadListItem>,
        excerpt: Option<String>,
    },
}

struct ThreadRename {
    thread: String,
    input: Entity<InputState>,
    _events: Subscription,
}

pub struct ThreadRailView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    search: Entity<InputState>,
    scope: ThreadScope,
    status_filter: ThreadStatusFilter,
    kind_filter: Option<ThreadKind>,
    search_query: String,
    search_generation: u64,
    search_hits: Option<Vec<ThreadSearchHit>>,
    _search_task: Option<Task<()>>,
    rows: Vec<RailRow>,
    rename: Option<ThreadRename>,
    list: ListState,
    compact_drawer: bool,
    render_count: Cell<usize>,
    _search_sub: Subscription,
}

impl ThreadRailView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        search: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_scope = if controller.active_project().is_empty() {
            ThreadScope::Global
        } else {
            ThreadScope::Project
        };
        let _search_sub =
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().trim().to_owned();
                    this.on_query_changed(query, cx);
                }
            });
        let mut rail = Self {
            panel,
            controller,
            search,
            scope: initial_scope,
            status_filter: ThreadStatusFilter::All,
            kind_filter: None,
            search_query: String::new(),
            search_generation: 0,
            search_hits: None,
            _search_task: None,
            rows: Vec::new(),
            rename: None,
            list: ListState::new(0, ListAlignment::Top, px(RAIL_OVERSCAN_PX)),
            compact_drawer: false,
            render_count: Cell::new(0),
            _search_sub,
        };
        rail.rebuild_rows(cx);
        rail
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub fn search_focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }

    pub(super) fn set_compact_drawer(&mut self, compact_drawer: bool, cx: &mut Context<Self>) {
        if self.compact_drawer != compact_drawer {
            self.compact_drawer = compact_drawer;
            cx.notify();
        }
    }

    pub fn set_scope(&mut self, scope: ThreadScope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.refresh_query_or_rows(cx);
    }

    pub fn set_status_filter(&mut self, filter: ThreadStatusFilter, cx: &mut Context<Self>) {
        if self.status_filter == filter {
            return;
        }
        self.status_filter = filter;
        self.refresh_query_or_rows(cx);
    }

    pub fn set_kind_filter(&mut self, kind: Option<ThreadKind>, cx: &mut Context<Self>) {
        if self.kind_filter == kind {
            return;
        }
        self.kind_filter = kind;
        self.refresh_query_or_rows(cx);
    }

    pub fn set_search_query(
        &mut self,
        query: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let q = query.into();
        self.search
            .update(cx, |input, cx| input.set_value(q.clone(), window, cx));
        self.on_query_changed(q.trim().to_owned(), cx);
    }

    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_search_query("", window, cx);
    }

    pub fn visible_thread_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                RailRow::Thread { item, .. } => Some(item.id.clone()),
                RailRow::SectionHeader { .. } => None,
            })
            .collect()
    }

    pub fn visible_group_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter_map(|row| match row {
                RailRow::SectionHeader {
                    group_id: Some(id), ..
                } => Some(id.clone()),
                _ => None,
            })
            .collect()
    }

    pub(super) fn sync_from_controller(&mut self, cx: &mut Context<Self>) {
        self.refresh_query_or_rows(cx);
    }

    fn row_of(&self, thread: &str) -> Option<usize> {
        let is_row =
            |row: &RailRow| matches!(row, RailRow::Thread { item, .. } if item.id == thread);
        self.rows.iter().position(is_row)
    }

    /// Turns the thread's title in the list into a field; `false` when the list doesn't hold it.
    pub(super) fn begin_rename(
        &mut self,
        thread: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(row) = self.row_of(thread) else {
            return false;
        };
        self.list.scroll_to_reveal_item(row);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title.to_owned()));
        input.update(cx, |input, cx| {
            input.select_all(window, cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, |rail, input, event, window, cx| {
            if rail.rename.as_ref().map(|rename| &rename.input) != Some(input) {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => rail.finish_rename(window, cx),
                InputEvent::Blur => {
                    rail.rename = None;
                    cx.notify();
                }
                InputEvent::Change | InputEvent::Focus => {}
            }
        });
        self.rename = Some(ThreadRename {
            thread: thread.to_owned(),
            input,
            _events: events,
        });
        cx.notify();
        true
    }

    fn finish_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = &self.rename else {
            return;
        };
        let name = rename.input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let thread = rename.thread.clone();
        self.end_rename(window, cx);
        self.controller.rename(&thread, &name);
        self.sync_from_controller(cx);
    }

    fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rename = None;
        cx.notify();
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.focus_panel(window, cx));
        });
    }

    fn on_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        if query == self.search_query && (!query.is_empty() || self.search_hits.is_none()) {
            return;
        }
        self.search_query = query;
        self.refresh_query_or_rows(cx);
    }

    fn refresh_query_or_rows(&mut self, cx: &mut Context<Self>) {
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        if self.search_query.is_empty() {
            self.search_hits = None;
            self._search_task = None;
            self.rebuild_rows(cx);
            cx.notify();
            return;
        }
        let filter = self.build_store_filter();
        let query = self.search_query.clone();
        let (tx, rx) = oneshot::channel::<Vec<ThreadSearchHit>>();
        let dispatched = self
            .controller
            .search_threads_async(query, filter, move |hits| {
                let _ = tx.send(hits);
            });
        if !dispatched {
            self.search_hits = Some(Vec::new());
            self.rebuild_rows(cx);
            cx.notify();
            return;
        }
        self._search_task = Some(cx.spawn(async move |this, cx| {
            if let Ok(hits) = rx.await {
                let _ = this.update(cx, |rail, cx| {
                    rail.apply_search_hits(generation, hits, cx);
                });
            }
        }));
    }

    fn apply_search_hits(
        &mut self,
        generation: u64,
        hits: Vec<ThreadSearchHit>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.search_generation {
            return;
        }
        self.search_hits = Some(hits);
        self.rebuild_rows(cx);
        cx.notify();
    }

    fn build_store_filter(&self) -> ThreadFilter {
        let active_project = self.controller.active_project();
        let project = (self.scope == ThreadScope::Project && !active_project.is_empty())
            .then_some(active_project);
        let pinned = (self.status_filter == ThreadStatusFilter::Pinned).then_some(true);
        let archived = Some(self.status_filter == ThreadStatusFilter::Archived);
        ThreadFilter {
            project,
            kind: self.kind_filter,
            pinned,
            archived,
        }
    }

    fn matches_live_status(&self, item: &ThreadListItem) -> bool {
        match self.status_filter {
            ThreadStatusFilter::All => !item.archived,
            ThreadStatusFilter::Running => !item.archived && item.state == "running",
            ThreadStatusFilter::NeedsAttention => {
                !item.archived && (item.needs_approval || item.unread || item.state == "cap")
            }
            ThreadStatusFilter::Pinned => !item.archived && item.pinned,
            ThreadStatusFilter::Archived => item.archived,
        }
    }

    fn rebuild_rows(&mut self, cx: &App) {
        let all = self.controller.threads();
        let active_project = self.controller.active_project();
        let mut rows = Vec::new();

        if let Some(hits) = &self.search_hits {
            let by_id: HashMap<&str, &ThreadListItem> =
                all.iter().map(|t| (t.id.as_str(), t)).collect();
            for hit in hits {
                let Some(&item) = by_id.get(hit.row.id.as_str()) else {
                    continue;
                };
                if !self.matches_live_status(item) {
                    continue;
                }
                let excerpt =
                    (!hit.matched_excerpt.is_empty()).then(|| hit.matched_excerpt.clone());
                rows.push(RailRow::Thread {
                    item: Box::new(item.clone()),
                    excerpt,
                });
            }
            follow_rows(&self.list, &mut self.rows, &rows, px(RAIL_ROW_HEIGHT_PX));
            return;
        }

        let matching: Vec<ThreadListItem> = all
            .into_iter()
            .filter(|t| {
                if self.scope == ThreadScope::Project
                    && !active_project.is_empty()
                    && !t.in_active_project
                {
                    return false;
                }
                if let Some(kind) = self.kind_filter
                    && t.kind != kind
                {
                    return false;
                }
                self.matches_live_status(t)
            })
            .collect();

        let mut placed: HashSet<String> = HashSet::new();

        if !matches!(
            self.status_filter,
            ThreadStatusFilter::Archived | ThreadStatusFilter::Pinned
        ) {
            let pinned: Vec<ThreadListItem> =
                matching.iter().filter(|t| t.pinned).cloned().collect();
            if !pinned.is_empty() {
                rows.push(RailRow::SectionHeader {
                    label: tr_cx(cx, "agent-section-pinned"),
                    count: pinned.len(),
                    group_id: None,
                    collapsed: false,
                    tucked: false,
                });
                for item in pinned {
                    placed.insert(item.id.clone());
                    rows.push(RailRow::Thread {
                        item: Box::new(item),
                        excerpt: None,
                    });
                }
            }
        }

        let groups = self.controller.groups();
        for group in groups {
            let tucked = self.controller.is_group_tucked(&group.id);
            if tucked && self.status_filter != ThreadStatusFilter::Archived {
                continue;
            }
            let members: Vec<ThreadListItem> = matching
                .iter()
                .filter(|t| {
                    !placed.contains(&t.id) && t.group_id.as_deref() == Some(group.id.as_str())
                })
                .cloned()
                .collect();
            if members.is_empty() {
                continue;
            }
            rows.push(RailRow::SectionHeader {
                label: SharedString::from(group.name.clone()),
                count: members.len(),
                group_id: Some(group.id.clone()),
                collapsed: group.collapsed,
                tucked,
            });
            for item in members {
                placed.insert(item.id.clone());
                if !group.collapsed {
                    rows.push(RailRow::Thread {
                        item: Box::new(item),
                        excerpt: None,
                    });
                }
            }
        }

        let now = now_ms();
        let zone = TimeZone::system();
        let mut last_day: Option<ThreadDay> = None;
        let remaining: Vec<ThreadListItem> = matching
            .into_iter()
            .filter(|t| !placed.contains(&t.id))
            .collect();

        if self.status_filter == ThreadStatusFilter::Archived && !remaining.is_empty() {
            rows.push(RailRow::SectionHeader {
                label: tr_cx(cx, "agent-section-archived"),
                count: remaining.len(),
                group_id: None,
                collapsed: false,
                tucked: false,
            });
            for item in remaining {
                rows.push(RailRow::Thread {
                    item: Box::new(item),
                    excerpt: None,
                });
            }
        } else {
            for item in remaining {
                let day = thread_day(&item, now, &zone);
                if last_day.as_ref() != Some(&day) {
                    let label = match &day {
                        ThreadDay::Project => tr_cx(cx, "agent-this-project"),
                        ThreadDay::Today => tr_cx(cx, "agent-today"),
                        ThreadDay::Yesterday => tr_cx(cx, "agent-yesterday"),
                        ThreadDay::Date(iso) => SharedString::from(iso.clone()),
                    };
                    rows.push(RailRow::SectionHeader {
                        label,
                        count: 0,
                        group_id: None,
                        collapsed: false,
                        tucked: false,
                    });
                    last_day = Some(day);
                }
                rows.push(RailRow::Thread {
                    item: Box::new(item),
                    excerpt: None,
                });
            }
        }

        follow_rows(&self.list, &mut self.rows, &rows, px(RAIL_ROW_HEIGHT_PX));
    }

    fn open_row_menu(
        &mut self,
        thread: &ThreadListItem,
        anchor: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = thread.id.clone();
        let title = if thread.title.is_empty() {
            tr_cx(cx, "agent-new-thread").to_string()
        } else {
            thread.title.clone()
        };
        let pinned = thread.pinned;
        let archived = thread.archived;
        let turn_index = thread.turn_count.saturating_sub(1) as usize;
        let current_group = thread.group_id.clone();
        let groups = self.controller.groups();

        let mut group_items: Vec<MenuItem> = vec![
            MenuItem::literal("group:none", tr_cx(cx, "agent-group-none"))
                .radio(current_group.is_none())
                .enabled(true)
                .closes_menu()
                .into(),
        ];
        for g in &groups {
            group_items.push(
                MenuItem::literal(
                    format!("group:set:{}", g.id),
                    SharedString::from(g.name.clone()),
                )
                .radio(current_group.as_deref() == Some(g.id.as_str()))
                .enabled(true)
                .closes_menu()
                .into(),
            );
        }
        group_items.push(MenuItem::Separator);
        group_items.push(
            MenuItem::literal("group:auto", tr_cx(cx, "agent-group-auto-episodes"))
                .icon("group-by-name")
                .enabled(true)
                .closes_menu()
                .into(),
        );
        group_items.push(
            MenuItem::literal("group:create", tr_cx(cx, "agent-group-new"))
                .icon("add")
                .enabled(true)
                .closes_menu()
                .into(),
        );

        let rows = vec![
            MenuItem::literal(
                "pin",
                tr_cx(
                    cx,
                    if pinned {
                        "agent-unpin-thread"
                    } else {
                        "agent-pin-thread"
                    },
                ),
            )
            .icon("checkpoint")
            .enabled(true)
            .closes_menu()
            .into(),
            MenuItem::literal("rename", tr_cx(cx, "agent-rename-thread-9db93a22"))
                .icon("edit")
                .enabled(true)
                .closes_menu()
                .into(),
            MenuItem::submenu("group", "agent-group-thread", group_items),
            MenuItem::literal(
                "archive",
                tr_cx(
                    cx,
                    if archived {
                        "agent-unarchive-thread"
                    } else {
                        "agent-archive-thread"
                    },
                ),
            )
            .icon(if archived { "show" } else { "hide" })
            .enabled(true)
            .closes_menu()
            .into(),
            MenuItem::literal("fork", tr_cx(cx, "agent-fork-thread"))
                .icon("branch")
                .enabled(thread.turn_count > 0)
                .closes_menu()
                .into(),
            MenuItem::Separator,
            MenuItem::literal("delete", tr_cx(cx, "agent-delete-thread-039099ac"))
                .icon("delete")
                .danger()
                .enabled(true)
                .closes_menu()
                .into(),
        ];

        let mut spec = ContextMenuSpec::new(anchor, rows);
        if let Some(below) = below {
            spec = spec.below(below);
        }
        let rail = cx.entity().downgrade();
        let panel = self.panel.clone();
        let controller = self.controller.clone();
        let spec = spec.on_activate(move |action, _, window, cx| {
            let action = action.to_owned();
            let id = id.clone();
            let title = title.clone();
            let rail = rail.clone();
            let panel = panel.clone();
            let controller = controller.clone();
            window.defer(cx, move |window, cx| match action.as_str() {
                "pin" => {
                    controller.set_pinned(&id, !pinned);
                    let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                }
                "archive" => {
                    controller.set_archived(&id, !archived);
                    let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                }
                "fork" => {
                    if let Some(forked) = controller.fork_from_turn(&id, turn_index) {
                        let _ =
                            panel.update(cx, |panel, cx| panel.show_thread(&forked, window, cx));
                    }
                    let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                }
                "rename" => {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.rename_thread(&id, &title, window, cx);
                    });
                }
                "delete" => {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.open_delete_thread_dialog(&id, &title, window, cx);
                    });
                }
                "group:none" => {
                    controller.assign_group(&id, None);
                    let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                }
                "group:auto" => {
                    controller.auto_group_episodes();
                    let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                }
                "group:create" => {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.ask_for_group(&id, window, cx);
                    });
                }
                other => {
                    if let Some(gid) = other.strip_prefix("group:set:") {
                        controller.assign_group(&id, Some(gid));
                        let _ = rail.update(cx, |r, cx| r.sync_from_controller(cx));
                    }
                }
            });
            true
        });
        show_context_menu(window, cx, spec);
    }

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());

        match row {
            RailRow::SectionHeader {
                label,
                count,
                group_id,
                collapsed,
                tucked,
            } => {
                let text = if count > 0 {
                    let mut args = FluentArgs::new();
                    args.set("arg1", label.to_string());
                    args.set("count", count as i64);
                    tr_fmt_cx(cx, "agent-group-count", &args)
                } else {
                    label.clone()
                };
                if let Some(gid) = group_id {
                    let rtl = program_direction(cx).is_rtl();
                    let chevron = if collapsed {
                        if rtl { "chevron-left" } else { "chevron-right" }
                    } else {
                        "chevron-down"
                    };
                    let mut args = FluentArgs::new();
                    args.set("arg1", label.to_string());
                    let aria = tr_fmt_cx(
                        cx,
                        if collapsed {
                            "agent-expand-group"
                        } else {
                            "agent-collapse-group"
                        },
                        &args,
                    );
                    let hover = colour_to_rgba(roles.hover());
                    flow_row(cx)
                        .id(("agentGroupHeader", ix))
                        .role(accesskit::Role::Button)
                        .aria_label(aria)
                        .w_full()
                        .px(px(6.0))
                        .pt(px(6.0))
                        .pb(px(3.0))
                        .items_center()
                        .gap(px(4.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.toggle_group_collapsed(&gid);
                            this.sync_from_controller(cx);
                        }))
                        .child(theme_icon(chevron, 12.0, true, window, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .type_role(TypeRole::SMALL, cx)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(muted)
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(text),
                        )
                        .when(tucked, |d| {
                            d.child(chip(tr_cx(cx, "agent-section-tucked"), roles.muted()))
                        })
                        .into_any_element()
                } else {
                    div()
                        .id(("agentSectionHeader", ix))
                        .w_full()
                        .px(px(6.0))
                        .pt(px(8.0))
                        .pb(px(3.0))
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(muted)
                        .child(text)
                        .into_any_element()
                }
            }
            RailRow::Thread { item, excerpt } => self.render_thread_row(ix, *item, excerpt, cx),
        }
    }

    fn render_thread_row(
        &self,
        ix: usize,
        thread: ThreadListItem,
        excerpt: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let select = colour_to_rgba(roles.select());
        let focus = colour_to_rgba(roles.focus());
        let raised = colour_to_rgba(roles.raised());
        let current = self.controller.current();
        let highlighted = thread.id == current;

        let cost = if thread.cost_unknown {
            tr_cx(cx, "agent-cost-not-reported").to_string()
        } else {
            format!("${:.2}", thread.cost)
        };
        let details = if let Some(excerpt) = excerpt {
            SharedString::from(excerpt)
        } else {
            let joined = [thread.files.join(", "), thread.model.clone(), cost]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            SharedString::from(joined)
        };
        let title = if thread.title.is_empty() {
            tr_cx(cx, "agent-new-thread")
        } else {
            SharedString::from(thread.title.clone())
        };

        let dot_colour = if thread.needs_approval {
            Some(roles.warning())
        } else if thread.state == "running" || thread.unread {
            Some(roles.accent())
        } else {
            None
        };

        let kind_badge = (thread.kind != ThreadKind::Chat)
            .then(|| chip(tr_cx(cx, kind_label_id(thread.kind)), roles.muted()));

        let id_click = thread.id.clone();
        let id_pin = thread.id.clone();
        let id_archive = thread.id.clone();
        let pinned = thread.pinned;
        let archived = thread.archived;
        let thread_key = thread.clone();
        let thread_right = thread.clone();
        let thread_more = thread.clone();

        let bounds = Rc::new(Cell::new(Bounds::default()));
        let drawn = bounds.clone();
        let more_bounds = bounds.clone();
        let panel_open = self.panel.clone();

        let renamed = self.rename.as_ref().filter(|it| it.thread == thread.id);
        let heading = match renamed {
            Some(rename) => div()
                .flex_1()
                .min_w_0()
                .child(
                    TextField::new("agentRenameField", &rename.input)
                        .aria_label(tr_cx(cx, "agent-thread-name"))
                        .error(rename.input.read(cx).value().trim().is_empty()),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation()),
            None => div()
                .flex_1()
                .min_w_0()
                .font_weight(if thread.unread || highlighted {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .type_role(TypeRole::SMALL, cx)
                .text_ellipsis()
                .whitespace_nowrap()
                .child(title.clone()),
        };

        flow_row(cx)
            .id(("agentThreadRow", ix))
            .role(accesskit::Role::ListItem)
            .aria_label(title.clone())
            .aria_description(details.clone())
            .aria_selected(highlighted)
            .tab_index(0)
            .focus_visible(move |s| s.border_color(focus))
            .border_1()
            .border_color(gpui::transparent_black())
            .relative()
            .w_full()
            .px(px(6.0))
            .py(px(5.0))
            .items_center()
            .gap(px(5.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .when(highlighted, |d| d.bg(select))
            .when(!highlighted, |d| d.hover(move |s| s.bg(raised)))
            .child(
                canvas(move |area, _, _| drawn.set(area), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if this.rename.is_some() {
                    if key.key == "escape" {
                        this.end_rename(window, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                if key.key == "menu" || (key.key == "f10" && key.modifiers.shift) {
                    let row = bounds.get();
                    this.open_row_menu(&thread_key, row.origin, Some(row), window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_row_menu(&thread_right, event.position, None, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(move |_: &ClickEvent, window, cx| {
                let _ = panel_open.update(cx, |panel, cx| panel.show_thread(&id_click, window, cx));
            })
            .when_some(dot_colour, |d, colour| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(6.0))
                        .rounded(px(3.0))
                        .bg(colour_to_rgba(colour)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        flow_row(cx)
                            .items_center()
                            .gap(px(4.0))
                            .child(heading)
                            .children(kind_badge)
                            .children(state_chip(&thread, &roles, cx)),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(muted)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(details),
                    ),
            )
            .child(
                flow_row(cx)
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        ToolButton::new(
                            ("agentThreadPin", ix),
                            "checkpoint",
                            tr_cx(
                                cx,
                                if pinned {
                                    "agent-unpin-thread"
                                } else {
                                    "agent-pin-thread"
                                },
                            ),
                        )
                        .checked(pinned)
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.controller.set_pinned(&id_pin, !pinned);
                                this.sync_from_controller(cx);
                            },
                        )),
                    )
                    .child(
                        ToolButton::new(
                            ("agentThreadArchive", ix),
                            if archived { "show" } else { "hide" },
                            tr_cx(
                                cx,
                                if archived {
                                    "agent-unarchive-thread"
                                } else {
                                    "agent-archive-thread"
                                },
                            ),
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.controller.set_archived(&id_archive, !archived);
                                this.sync_from_controller(cx);
                            },
                        )),
                    )
                    .child(
                        ToolButton::new(
                            ("agentThreadMore", ix),
                            "panel-menu",
                            tr_cx(cx, "workspace-more-options"),
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                let row = more_bounds.get();
                                this.open_row_menu(&thread_more, row.origin, Some(row), window, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn filter_pill(
        &self,
        id: &'static str,
        label: SharedString,
        active: bool,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let hover = colour_to_rgba(roles.hover());
        let (bg, border, ink) = if active {
            let fill = theme.tint_fill(roles.accent(), 0.16);
            (
                colour_to_rgba(fill),
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.text()),
            )
        } else {
            (
                colour_to_rgba(roles.panel()),
                colour_to_rgba(roles.line()),
                colour_to_rgba(roles.muted()),
            )
        };
        div()
            .id(id)
            .role(accesskit::Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(bg)
            .border_1()
            .border_color(border)
            .type_role(TypeRole::SMALL, cx)
            .text_color(ink)
            .whitespace_nowrap()
            .cursor_pointer()
            .when(!active, |d| d.hover(move |s| s.bg(hover)))
            .child(label)
    }
}

impl Render for ThreadRailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        if let Some(rename) = &self.rename
            && self.row_of(&rename.thread).is_none()
        {
            self.rename = None;
        }
        let roles = active_theme(cx).roles;
        let has_project = !self.controller.active_project().is_empty();
        let panel_close = self.panel.clone();

        let search = TextField::new("agentThreadSearch", &self.search)
            .height(ThemeMetrics::CONTROL_HEIGHT + 2.0)
            .aria_label(tr_cx(cx, "agent-search-threads"));

        let scope_row = flow_row(cx)
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .when(has_project, |d| {
                d.child(
                    self.filter_pill(
                        "agentScopeProject",
                        tr_cx(cx, "agent-this-project"),
                        self.scope == ThreadScope::Project,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_scope(ThreadScope::Project, cx);
                    })),
                )
            })
            .child(
                self.filter_pill(
                    "agentScopeGlobal",
                    tr_cx(cx, "agent-scope-all-threads"),
                    self.scope == ThreadScope::Global || !has_project,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.set_scope(ThreadScope::Global, cx);
                })),
            )
            .when(self.compact_drawer, |d| {
                d.child(
                    div()
                        .map(|d| match program_direction(cx) {
                            LayoutDirection::Ltr => d.ml_auto(),
                            LayoutDirection::Rtl => d.mr_auto(),
                        })
                        .child(
                            ToolButton::new(
                                "agentCloseThreadsDrawer",
                                "tab-close",
                                tr_cx(cx, "agent-close-threads-drawer"),
                            )
                            .on_click(
                                move |_: &ClickEvent, window, cx| {
                                    let _ = panel_close.update(cx, |panel, cx| {
                                        panel.close_compact_drawer(window, cx);
                                    });
                                },
                            ),
                        ),
                )
            });

        let status_pills = [
            (
                "agentFilterAll",
                "agent-filter-all",
                ThreadStatusFilter::All,
            ),
            (
                "agentFilterRunning",
                "agent-filter-running",
                ThreadStatusFilter::Running,
            ),
            (
                "agentFilterNeedsAttention",
                "agent-filter-needs-attention",
                ThreadStatusFilter::NeedsAttention,
            ),
            (
                "agentFilterPinned",
                "agent-filter-pinned",
                ThreadStatusFilter::Pinned,
            ),
            (
                "agentFilterArchived",
                "agent-filter-archived",
                ThreadStatusFilter::Archived,
            ),
        ];
        let mut status_row = flow_row(cx).flex_none().flex_wrap().gap(px(4.0));
        for (id, ftl, filter) in status_pills {
            status_row = status_row.child(
                self.filter_pill(id, tr_cx(cx, ftl), self.status_filter == filter, cx)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_status_filter(filter, cx);
                    })),
            );
        }

        let kind_pills = [
            ("agentKindAll", "agent-filter-all", None),
            ("agentKindChat", "agent-kind-chat", Some(ThreadKind::Chat)),
            (
                "agentKindHonya",
                "agent-kind-honya",
                Some(ThreadKind::Honya),
            ),
            (
                "agentKindTypeset",
                "agent-kind-typeset",
                Some(ThreadKind::Typeset),
            ),
            (
                "agentKindSwarm",
                "agent-kind-swarm",
                Some(ThreadKind::Swarm),
            ),
        ];
        let mut kind_row = flow_row(cx).flex_none().flex_wrap().gap(px(4.0));
        for (id, ftl, kind) in kind_pills {
            kind_row = kind_row.child(
                self.filter_pill(id, tr_cx(cx, ftl), self.kind_filter == kind, cx)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_kind_filter(kind, cx);
                    })),
            );
        }

        let list_body: AnyElement = if self.rows.is_empty() {
            let empty_text = if !self.search_query.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", self.search_query.clone());
                tr_fmt_cx(cx, "agent-no-threads-match", &args)
            } else {
                tr_cx(cx, "agent-no-threads-in-filter")
            };
            div()
                .flex_1()
                .min_h_0()
                .child(EmptyStateView::new(empty_text))
                .into_any_element()
        } else {
            let rows = list(self.list.clone(), cx.processor(Self::render_row));
            div()
                .id("agentThreadRows")
                .role(accesskit::Role::List)
                .aria_label(tr_cx(cx, "agent-threads"))
                .flex_1()
                .min_h_0()
                .relative()
                .child(rows.size_full().px(px(4.0)).pb(panel_padding_px()))
                .child(ScrollBar::vertical("agentThreadsScrollBar", &self.list).at_edge())
                .into_any_element()
        };

        div()
            .id("agentThreadsList")
            .role(accesskit::Role::Navigation)
            .aria_label(tr_cx(cx, "agent-threads"))
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .text_align_for(program_direction(cx))
            .child(
                div()
                    .flex_none()
                    .p(panel_padding_px())
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(scope_row)
                    .child(search)
                    .child(status_row)
                    .child(kind_row),
            )
            .child(hairline(cx))
            .child(list_body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_days_follow_the_local_calendar() {
        let ms = |stamp: &str| {
            let stamp: Timestamp = stamp.parse().expect("timestamp");
            stamp.as_millisecond()
        };
        for (hours, updated, now, day) in [
            (
                9,
                "2026-05-09T11:00:00Z",
                "2026-05-09T23:00:00Z",
                ThreadDay::Yesterday,
            ),
            (
                -8,
                "2026-05-09T23:00:00Z",
                "2026-05-10T01:00:00Z",
                ThreadDay::Today,
            ),
            (
                9,
                "2026-05-07T20:00:00Z",
                "2026-05-09T23:00:00Z",
                ThreadDay::Date("2026-05-08".to_owned()),
            ),
        ] {
            let zone = TimeZone::fixed(jiff::tz::offset(hours));
            assert_eq!(local_day(ms(updated), ms(now), &zone), day, "{updated}");
        }
    }
}
