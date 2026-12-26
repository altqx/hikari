use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Entity, MouseButton, ScrollHandle, SharedString, Window, anchored,
    deferred, div, point, prelude::*, px,
};
use hikari_shell::controls::{ScrollBar, scroll_area};
use hikari_shell::{HotkeyWindow, LocaleDirectionExt as _};

use crate::controller::{CanvasWireItem, NodeEffectsController};
use crate::field_inputs::FieldKey;
use crate::geometry::Pt;
use crate::graph_view::NodeGraphView;
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{shortcut_text, tr, tr_args, tr_count, wire_problem_text};
use crate::widgets::{MenuEntry, MenuItem, Pal, popup_frame};

/// What a canvas menu acts on.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuContext {
    Nodes(Vec<String>),
    Canvas,
    Wire(CanvasWireItem),
    Port(PortInfo),
    Frame(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PortInfo {
    pub node: String,
    pub name: String,
    pub port_type: String,
    pub type_title_id: &'static str,
    pub input: bool,
    pub wired: bool,
    pub changed: bool,
    pub fallback: String,
    pub has_field: bool,
    pub shown: bool,
}

/// The port menu's Connect to… / Connect from… search popup.
pub struct ConnectPopup {
    pub port: PortInfo,
    pub at: Pt,
    pub search: String,
    pub current: Option<usize>,
    scroll: ScrollHandle,
}

const TYPESETTING_ICONS: &[&str] = &[
    "graph-shake",
    "graph-typewriter",
    "graph-fade-by-letter",
    "graph-wobble",
    "graph-bounce",
    "graph-focus-lines",
    "graph-grain",
    "graph-chromatic-aberration",
    "graph-randomove",
    "graph-karaoke-to-alpha",
];

fn keys(cx: &App, action: &str) -> String {
    shortcut_text(cx, action, HotkeyWindow::NodeGraph)
}

fn port_name(cx: &App, node: &str, port: &str) -> String {
    tr_args(cx, "node-effects-text-0a130562", &[node, port])
}

fn item(id: &str, icon: &'static str, text_id: &str, cx: &App) -> MenuItem {
    MenuItem::new(id, tr(cx, text_id)).icon(icon)
}

pub fn entries(ctx: &MenuContext, view: &NodeGraphView, cx: &App) -> Vec<MenuEntry> {
    let editable = view.editable(cx);
    let c = view.effects().read(cx).controller();
    match ctx {
        MenuContext::Nodes(ids) => {
            let single = (ids.len() == 1).then(|| view.node(&ids[0])).flatten();
            let mut out = Vec::new();
            if ids.len() > 1 {
                out.push(MenuEntry::Heading(tr_count(
                    cx,
                    "node-effects-nodes-c6df613e",
                    ids.len(),
                    &[],
                )));
            }
            if single.is_some() {
                out.push(
                    item("rename", "edit", "node-effects-rename-194fe08b", cx)
                        .keys(keys(cx, "NODE_GRAPH_RENAME"))
                        .enabled(editable)
                        .entry(),
                );
            }
            out.extend([
                item("duplicate", "duplicate", "node-effects-duplicate", cx)
                    .keys(keys(cx, "NODE_GRAPH_DUPLICATE"))
                    .enabled(editable)
                    .entry(),
                item("copy", "edit-copy", "node-effects-copy-a99274c1", cx)
                    .keys(keys(cx, "NODE_GRAPH_COPY"))
                    .entry(),
                item("cut", "edit-cut", "node-effects-cut", cx)
                    .keys(keys(cx, "NODE_GRAPH_CUT"))
                    .enabled(editable)
                    .entry(),
                MenuEntry::Separator,
                item(
                    "disconnect-all",
                    "node-disconnect",
                    "node-effects-disconnect-all",
                    cx,
                )
                .enabled(editable)
                .entry(),
                MenuItem::new("bypass", tr(cx, "node-effects-bypass"))
                    .keys(keys(cx, "NODE_GRAPH_BYPASS"))
                    .checked(view.every(ids, |n| n.bypass))
                    .enabled(editable)
                    .entry(),
                MenuItem::new("collapse", tr(cx, "node-effects-collapse"))
                    .keys(keys(cx, "NODE_GRAPH_COLLAPSE"))
                    .checked(view.every(ids, |n| n.collapsed))
                    .enabled(editable)
                    .entry(),
                MenuEntry::Separator,
                item("group", "layers", "node-effects-group", cx)
                    .keys(keys(cx, "NODE_GRAPH_GROUP"))
                    .enabled(editable)
                    .entry(),
                item("frame", "node-frame", "node-effects-put-in-a-frame", cx)
                    .keys(keys(cx, "NODE_GRAPH_FRAME"))
                    .enabled(editable)
                    .entry(),
                MenuEntry::Separator,
            ]);
            if let Some(n) = single.filter(|n| n.known && !n.node_type.starts_with("plugin:")) {
                out.push(
                    MenuItem::new("about", tr_args(cx, "node-effects-about", &[&n.title]))
                        .icon("help")
                        .keys(keys(cx, "NODE_GRAPH_ABOUT"))
                        .entry(),
                );
            }
            out.push(
                item("delete", "delete", "node-effects-delete", cx)
                    .keys(keys(cx, "NODE_GRAPH_DELETE"))
                    .danger()
                    .enabled(editable)
                    .entry(),
            );
            out
        }
        MenuContext::Canvas => vec![
            item("add", "add", "node-effects-add-node-3cc62b1b", cx)
                .keys(keys(cx, "NODE_GRAPH_ADD_NODE"))
                .enabled(editable)
                .entry(),
            item("paste", "edit-paste", "node-effects-paste", cx)
                .keys(keys(cx, "NODE_GRAPH_PASTE"))
                .enabled(editable && c.can_paste())
                .entry(),
            MenuEntry::Separator,
            item("select-all", "select-all", "node-effects-select-all", cx)
                .keys(keys(cx, "NODE_GRAPH_SELECT_ALL"))
                .entry(),
            item("add-frame", "node-frame", "node-effects-add-a-frame", cx)
                .keys(keys(cx, "NODE_GRAPH_FRAME"))
                .enabled(editable)
                .entry(),
            item("fit", "zoom-reset", "node-effects-fit-the-graph", cx)
                .keys(keys(cx, "NODE_GRAPH_FIT"))
                .entry(),
            item("zoom-100", "zoom-reset", "node-effects-zoom-to-100", cx)
                .keys(keys(cx, "NODE_GRAPH_ZOOM_100"))
                .entry(),
        ],
        MenuContext::Wire(w) => vec![
            MenuEntry::Heading(tr_args(
                cx,
                "node-effects-text-6294ebef",
                &[
                    &port_name(cx, &w.from_node, &w.from_port),
                    &port_name(cx, &w.to_node, &w.to_port),
                ],
            )),
            item(
                "insert",
                "add",
                "node-effects-insert-a-node-here-7c43d2c9",
                cx,
            )
            .enabled(editable)
            .entry(),
            item(
                "reroute",
                "node-reroute",
                "node-effects-add-a-reroute-point",
                cx,
            )
            .enabled(editable)
            .entry(),
            MenuEntry::Separator,
            MenuItem::new(
                "go-from",
                tr_args(cx, "node-effects-go-to", &[&w.from_node]),
            )
            .icon("go-to-selection")
            .entry(),
            MenuItem::new("go-to", tr_args(cx, "node-effects-go-to", &[&w.to_node]))
                .icon("go-to-selection")
                .entry(),
            MenuEntry::Separator,
            item(
                "disconnect-wire",
                "node-disconnect",
                "node-effects-disconnect",
                cx,
            )
            .keys(keys(cx, "NODE_GRAPH_DELETE"))
            .enabled(editable)
            .entry(),
        ],
        MenuContext::Port(p) => {
            let mut out = vec![
                MenuEntry::Heading(tr_args(
                    cx,
                    "node-effects-text-185ea33c",
                    &[&port_name(cx, &p.node, &p.name), &tr(cx, p.type_title_id)],
                )),
                item(
                    "connect",
                    "link",
                    if p.input {
                        "node-effects-connect-from"
                    } else {
                        "node-effects-connect-to"
                    },
                    cx,
                )
                .enabled(editable)
                .entry(),
            ];
            if p.wired {
                out.push(
                    item(
                        "disconnect-port",
                        "node-disconnect",
                        "node-effects-disconnect",
                        cx,
                    )
                    .enabled(editable)
                    .entry(),
                );
            }
            if p.changed {
                let text = if p.fallback.is_empty() {
                    tr(cx, "node-effects-reset-to-the-default")
                } else {
                    tr_args(cx, "node-effects-reset-to", &[&p.fallback])
                };
                out.push(
                    MenuItem::new("reset", text)
                        .icon("restore-default")
                        .enabled(editable)
                        .entry(),
                );
            }
            if p.has_field {
                out.push(
                    MenuItem::new("show", tr(cx, "node-effects-show-on-the-node"))
                        .checked(p.shown)
                        .enabled(editable)
                        .entry(),
                );
            }
            out
        }
        MenuContext::Frame(_) => vec![
            item("rename-frame", "edit", "node-effects-rename-194fe08b", cx)
                .enabled(editable)
                .entry(),
            MenuEntry::Separator,
            item(
                "delete-frame",
                "delete",
                "node-effects-delete-the-frame",
                cx,
            )
            .keys(keys(cx, "NODE_GRAPH_DELETE"))
            .danger()
            .enabled(editable)
            .entry(),
        ],
    }
}

/// Runs the canvas menu row `id` for the context the menu opened on.
pub fn pick(
    view: &mut NodeGraphView,
    id: &str,
    window: &mut Window,
    cx: &mut Context<NodeGraphView>,
) {
    let Some((ctx, at)) = view.menu_context.take() else {
        return;
    };
    match (ctx, id) {
        (MenuContext::Nodes(ids), id) => match id {
            "rename" => view.start_rename(&ids[0], cx),
            "duplicate" => {
                view.run_hotkey("NODE_GRAPH_DUPLICATE", window, cx);
            }
            "copy" => {
                view.copy(cx);
            }
            "cut" => {
                view.run_hotkey("NODE_GRAPH_CUT", window, cx);
            }
            "disconnect-all" => {
                view.edit(cx, |c, s| {
                    for id in &ids {
                        c.disconnect_all(id, s);
                    }
                });
            }
            "bypass" => view.toggle_bypass(ids, cx),
            "collapse" => view.toggle_collapse(ids, cx),
            "group" => {
                view.run_hotkey("NODE_GRAPH_GROUP", window, cx);
            }
            "frame" => view.put_in_frame(&ids, cx),
            "about" => {
                if let Some(n) = view.node(&ids[0]) {
                    let t = n.node_type.clone();
                    view.effects().read(cx).controller().open_node_guide(&t);
                }
            }
            "delete" => {
                view.run_hotkey("NODE_GRAPH_DELETE", window, cx);
            }
            _ => {}
        },
        (MenuContext::Canvas, id) => match id {
            "add" => view.open_add(Some(at), "", cx),
            "paste" => {
                view.paste_at(at, cx);
            }
            "select-all" => {
                view.run_hotkey("NODE_GRAPH_SELECT_ALL", window, cx);
            }
            "add-frame" => view.add_frame_at(at, cx),
            "fit" => {
                view.run_hotkey("NODE_GRAPH_FIT", window, cx);
            }
            "zoom-100" => {
                view.run_hotkey("NODE_GRAPH_ZOOM_100", window, cx);
            }
            _ => {}
        },
        (MenuContext::Wire(w), id) => match id {
            "insert" => view.open_insert(&w, Some(at), cx),
            "reroute" => view.add_reroute_at(&w, at, cx),
            "go-from" => view.go_to(&w.from_node, cx),
            "go-to" => view.go_to(&w.to_node, cx),
            "disconnect-wire" => view.remove_wire(&w, cx),
            _ => {}
        },
        (MenuContext::Port(p), id) => match id {
            "connect" => {
                let mut popup = ConnectPopup {
                    port: p,
                    at,
                    search: String::new(),
                    current: None,
                    scroll: ScrollHandle::new(),
                };
                popup.current = (!shown_choices(&popup, view.effects().read(cx).controller())
                    .is_empty())
                .then_some(0);
                view.connect = Some(popup);
            }
            "disconnect-port" => {
                view.edit(cx, |c, s| {
                    if p.input {
                        c.disconnect_input(&p.node, &p.name, s);
                    } else {
                        c.disconnect_output(&p.node, &p.name, s);
                    }
                });
            }
            "reset" => {
                view.edit(cx, |c, s| c.reset_field(&p.node, &p.name, s));
            }
            "show" => {
                view.edit(cx, |c, s| c.set_input_shown(&p.node, &p.name, !p.shown, s));
            }
            _ => {}
        },
        (MenuContext::Frame(i), id) => match id {
            "rename-frame" => view.start_frame_rename(i, cx),
            "delete-frame" => view.remove_frame(i, cx),
            _ => {}
        },
    }
    cx.notify();
}

fn shown_choices(
    popup: &ConnectPopup,
    c: &NodeEffectsController,
) -> Vec<crate::controller::ConnectChoice> {
    let query = popup.search.trim().to_lowercase();
    c.connect_choices(&popup.port.node, &popup.port.name, popup.port.input)
        .into_iter()
        .filter(|ch| {
            query.is_empty()
                || ch.node.to_lowercase().contains(&query)
                || ch.port.to_lowercase().contains(&query)
                || ch.title.to_lowercase().contains(&query)
        })
        .collect()
}

fn choose_connect(view: &mut NodeGraphView, index: Option<usize>, cx: &mut Context<NodeGraphView>) {
    let Some(popup) = view.connect.take() else {
        return;
    };
    let choices = shown_choices(&popup, view.effects().read(cx).controller());
    let Some(ch) = index.and_then(|i| choices.get(i)).cloned() else {
        view.connect = Some(popup);
        return;
    };
    let p = popup.port;
    let problem = view
        .edit(cx, |c, s| {
            if p.input {
                c.connect_ports(&ch.node, &ch.port, &p.node, &p.name, s)
            } else {
                c.connect_ports(&p.node, &p.name, &ch.node, &ch.port, s)
            }
        })
        .flatten();
    view.show_refusal(
        problem
            .map(|problem| wire_problem_text(cx, problem))
            .unwrap_or_default(),
        cx,
    );
}

pub(crate) fn search_connect(
    view: &mut NodeGraphView,
    text: String,
    cx: &mut Context<NodeGraphView>,
) {
    let effects = view.effects().clone();
    if let Some(popup) = view.connect.as_mut() {
        popup.search = text;
        let n = shown_choices(popup, effects.read(cx).controller()).len();
        popup.current = (n > 0).then_some(0);
    }
}

pub(crate) fn connect_key(
    view: &mut NodeGraphView,
    key: FieldKey,
    cx: &mut Context<NodeGraphView>,
) {
    let effects = view.effects().clone();
    let Some(popup) = view.connect.as_mut() else {
        return;
    };
    match key {
        FieldKey::Cancel => view.connect = None,
        FieldKey::Up | FieldKey::Down => {
            let n = shown_choices(popup, effects.read(cx).controller()).len();
            if n > 0 {
                let i = popup.current.unwrap_or(0);
                popup.current = Some(if key == FieldKey::Down {
                    (i + 1).min(n - 1)
                } else {
                    i.saturating_sub(1)
                });
                popup.scroll.scroll_to_item(popup.current.unwrap_or(0));
            }
        }
        FieldKey::Accept { .. } => {
            let i = popup.current;
            choose_connect(view, i, cx);
        }
        FieldKey::Tab { .. } => {}
    }
}

impl ConnectPopup {
    pub(crate) fn search_placeholder(&self, cx: &App) -> String {
        tr(
            cx,
            if self.port.input {
                "node-effects-search-outputs"
            } else {
                "node-effects-search-inputs"
            },
        )
    }
}

pub fn render_connect(
    view: &NodeGraphView,
    viewport: (f64, f64),
    origin: gpui::Point<gpui::Pixels>,
    pal: &Pal,
    cx: &mut Context<NodeGraphView>,
) -> AnyElement {
    let Some(popup) = view.connect.as_ref() else {
        return div().into_any_element();
    };
    let choices = shown_choices(popup, view.effects().read(cx).controller());
    let mut col = popup_frame(pal)
        .bg(pal.panel)
        .occlude()
        .w(px(280.0))
        .max_h(px(320.0))
        .p(px(6.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .text_align_for(pal.dir)
        .children(view.typing_field(cx));
    if choices.is_empty() {
        col = col.child(
            div()
                .w_full()
                .text_color(pal.muted)
                .child(SharedString::from(tr(
                    cx,
                    if popup.port.input {
                        "node-effects-no-output-can-feed-this"
                    } else {
                        "node-effects-no-input-can-take-this"
                    },
                ))),
        );
    }
    let mut list = div()
        .id("node-connect-list")
        .w_full()
        .max_h(px(240.0))
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&popup.scroll);
    for (i, ch) in choices.iter().enumerate() {
        let lit = popup.current == Some(i);
        let fg = if lit { pal.on_accent } else { pal.text };
        let muted = if lit { pal.on_accent } else { pal.muted };
        let hover = pal.hover;
        list = list.child(
            div()
                .id(("node-connect-choice", i))
                .h(px(30.0))
                .flex_shrink_0()
                .px(px(8.0))
                .flex()
                .flex_row_for(pal.dir)
                .items_center()
                .gap(px(4.0))
                .rounded(px(4.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .when(lit, |d| d.bg(pal.accent))
                .when(!lit, move |d| d.hover(move |s| s.bg(hover)))
                .cursor_pointer()
                .child(
                    div()
                        .text_color(fg)
                        .child(SharedString::from(port_name(cx, &ch.node, &ch.port))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_color(muted)
                        .text_ellipsis()
                        .child(SharedString::from(ch.title.clone())),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        choose_connect(this, Some(i), cx);
                        cx.notify();
                    }),
                ),
        );
    }
    col = col
        .child(scroll_area(
            div().w_full().max_h(px(240.0)),
            list,
            ScrollBar::vertical("node-connect-scroll-bar", &popup.scroll),
        ))
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.connect = None;
            cx.notify();
        }));
    let height = 320.0f64.min(
        52.0 + 30.0 * choices.len().min(8) as f64 + if choices.is_empty() { 22.0 } else { 0.0 },
    );
    let x = popup.at.0.min(viewport.0 - 280.0).max(0.0);
    let y = popup.at.1.min(viewport.1 - height).max(0.0);
    deferred(
        anchored()
            .position(origin + point(px(x as f32), px(y as f32)))
            .child(col),
    )
    .with_priority(1)
    .into_any_element()
}

/// The From a preset menu (`NodePresetMenu.qml`).
pub fn preset_entries(cx: &App) -> Vec<MenuEntry> {
    let mut out = vec![MenuEntry::Heading(tr(cx, "node-effects-for-karaoke-lines"))];
    for (i, title_id, about) in NodeEffectsController::presets() {
        out.push(
            MenuItem::new(format!("preset:{i}"), tr(cx, title_id))
                .icon("node-editor")
                .described(tr(cx, about))
                .entry(),
        );
    }
    out.push(MenuEntry::Separator);
    out.push(MenuEntry::Heading(tr(
        cx,
        "node-effects-for-selected-lines",
    )));
    for (i, title_id, about) in NodeEffectsController::typesetting_presets() {
        out.push(
            MenuItem::new(format!("typeset:{i}"), tr(cx, title_id))
                .icon(TYPESETTING_ICONS.get(i).copied().unwrap_or("node-editor"))
                .described(tr(cx, about))
                .entry(),
        );
    }
    out
}

/// The From the library menu (`NodeLibraryMenu.qml`); `inserting` offers snippets instead of
/// whole graphs and drops Manage library….
pub fn library_entries(c: &NodeEffectsController, inserting: bool, cx: &App) -> Vec<MenuEntry> {
    let tiers = c.library();
    let graphs = |tier: &str| {
        tiers
            .iter()
            .find(|t| t.tier == tier)
            .map(|t| t.graphs.clone())
            .unwrap_or_default()
    };
    let project = graphs("project");
    let user = graphs("user");
    let plugins = c.plugin_library();
    let empty = project.is_empty() && user.is_empty() && plugins.is_empty();
    let mut out = Vec::new();
    let headed = c.has_project_library();
    for (tier, list, heading) in [
        ("project", &project, "node-effects-this-project"),
        ("user", &user, "node-effects-yours"),
    ] {
        if headed && !list.is_empty() {
            out.push(MenuEntry::Heading(tr(cx, heading)));
        }
        for name in list.iter() {
            out.push(
                MenuItem::new(format!("library:{tier}:{name}"), name.clone())
                    .icon("node-library")
                    .entry(),
            );
        }
    }
    if !plugins.is_empty() && (!project.is_empty() || !user.is_empty()) {
        out.push(MenuEntry::Separator);
    }
    for group in plugins {
        out.push(MenuEntry::Submenu {
            icon: Some("plugins"),
            text: group.name.clone(),
            enabled: true,
            entries: group
                .graphs
                .iter()
                .map(|g| {
                    MenuItem::new(format!("plugin:{}", g.file.display()), g.title.clone())
                        .icon("node-library")
                        .entry()
                })
                .collect(),
        });
    }
    if !inserting {
        if !empty {
            out.push(MenuEntry::Separator);
        }
        out.push(
            item(
                "manage",
                "node-library",
                "node-effects-manage-library-db06d733",
                cx,
            )
            .entry(),
        );
    }
    out
}

/// Runs a row of the preset or library menu: a new graph from a preset, the library or a plugin.
pub fn pick_graph_source(effects: &Entity<NodeEffects>, id: &str, cx: &mut App) {
    let preset = id
        .strip_prefix("preset:")
        .and_then(|i| i.parse::<usize>().ok())
        .map(|i| {
            let title = NodeEffectsController::presets()
                .into_iter()
                .find(|(idx, _, _)| *idx == i)
                .map(|(_, title_id, _)| tr(cx, title_id))
                .unwrap_or_default();
            (i, title)
        });
    let typeset = id
        .strip_prefix("typeset:")
        .and_then(|i| i.parse::<usize>().ok())
        .map(|i| {
            let title = NodeEffectsController::typesetting_presets()
                .into_iter()
                .find(|(idx, _, _)| *idx == i)
                .map(|(_, title_id, _)| tr(cx, title_id))
                .unwrap_or_default();
            (i, title)
        });
    let id = id.to_owned();
    effects.update(cx, |e, cx| {
        if id == "manage" {
            e.request(NodeEffectsEvent::ManageLibrary, cx);
            return;
        }
        e.edit(cx, |c, s| {
            if let Some((i, title)) = &preset {
                c.add_preset(*i, title, s);
            } else if let Some((i, title)) = &typeset {
                c.add_typesetting_graph(*i, title, s);
            } else if let Some(rest) = id.strip_prefix("library:") {
                if let Some((tier, name)) = rest.split_once(':') {
                    c.add_from_library(tier, name, s);
                }
            } else if let Some(file) = id.strip_prefix("plugin:") {
                c.add_from_plugin(&PathBuf::from(file), s);
            }
        });
        e.request(NodeEffectsEvent::FocusGraph, cx);
    });
}
