use gpui::{
    AnyElement, App, Context, Entity, FontWeight, Keystroke, MouseButton, Pixels, Point,
    ScrollHandle, SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};

use crate::controller::{CanvasWireItem, CatalogueEntry};
use crate::geometry::Pt;
use crate::graph_view::{NodeGraphView, PendingWire};
use crate::state::NodeEffects;
use crate::text::{tr, tr_args, tr_count};
use crate::widgets::{
    BODY_SIZE, Pal, TextInput, TextKey, alpha, code_spans, keycap, label, text_field,
};

const CHIPS: &[(&str, &str, &[&str])] = &[
    ("all", "node-effects-all", &[]),
    ("units", "node-effects-units", &["units"]),
    (
        "maths",
        "node-effects-maths",
        &["math", "values", "time", "audio"],
    ),
    ("colour", "node-effects-colour", &["colours"]),
    ("tags", "node-effects-tags", &["tags"]),
    ("text", "node-effects-text-a933a209", &["text", "drawings"]),
    ("snippets", "node-effects-snippets-3f1ec35a", &[]),
    ("plugins", "node-effects-plugins", &[]),
];

/// What a key or click in the Add popup asks the canvas to do.
#[derive(Debug, Clone, PartialEq)]
pub enum AddPopupAction {
    None,
    Close,
    Node {
        node_type: String,
        keep_open: bool,
    },
    Snippet {
        tier: String,
        name: String,
        keep_open: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Row {
    Heading(String),
    Node {
        entry: CatalogueEntry,
        by_description: bool,
    },
    Snippet {
        tier: String,
        name: String,
        title: String,
        plugin: String,
    },
}

impl Row {
    fn title(&self) -> &str {
        match self {
            Row::Heading(t) => t,
            Row::Node { entry, .. } => &entry.title,
            Row::Snippet { title, .. } => title,
        }
    }
}

/// The Add node popup of the Graph panel (`NodeAddPopup.qml`).
pub struct AddPopup {
    pub at: Option<Pt>,
    pub from: Option<PendingWire>,
    pub into: Option<CanvasWireItem>,
    pub chip: &'static str,
    pub search: TextInput,
    pub current: Option<usize>,
    scroll: ScrollHandle,
}

pub(crate) fn type_title(cx: &App, t: &str) -> String {
    let id = match t {
        "Number" => "node-effects-number",
        "Text" => "node-effects-text-a933a209",
        "Colour" => "node-effects-colour",
        "Alpha" => "node-effects-alpha-47ae0306",
        "Time" => "node-effects-time-64d916b3",
        "Point" => "node-effects-point",
        "Tags" => "node-effects-tags",
        "Drawing" => "node-effects-drawing",
        "Bool" => "node-effects-yes-or-no",
        "Units" => "node-effects-units",
        _ => return t.to_owned(),
    };
    tr(cx, id)
}

fn tier_title(cx: &App, tier: &str, plugin: &str) -> String {
    match tier {
        "project" => tr(cx, "node-effects-this-project"),
        "user" => tr(cx, "node-effects-yours"),
        _ => plugin.to_owned(),
    }
}

impl AddPopup {
    pub fn open<V>(
        at: Option<Pt>,
        from: Option<PendingWire>,
        into: Option<CanvasWireItem>,
        text: &str,
        effects: &Entity<NodeEffects>,
        cx: &Context<V>,
    ) -> Self {
        let mut popup = Self {
            at,
            from,
            into,
            chip: "all",
            search: TextInput::new(text),
            current: None,
            scroll: ScrollHandle::new(),
        };
        popup.reset_current(effects, cx);
        popup
    }

    fn fitting(&self) -> bool {
        self.from.is_some() || self.into.is_some()
    }

    fn query(&self) -> String {
        self.search.trimmed().to_lowercase()
    }

    fn chips(
        &self,
        effects: &NodeEffects,
    ) -> Vec<(&'static str, &'static str, &'static [&'static str])> {
        let plugins = effects
            .controller()
            .catalogue_entries()
            .iter()
            .any(|e| !e.plugin.is_empty());
        CHIPS
            .iter()
            .filter(|c| c.0 != "plugins" || plugins)
            .copied()
            .collect()
    }

    fn fits(&self, effects: &NodeEffects) -> Option<std::collections::BTreeMap<String, String>> {
        let c = effects.controller();
        if let Some(from) = &self.from {
            return Some(c.inputs_taking(&from.port_type));
        }
        let into = self.into.as_ref()?;
        let taking = c.inputs_taking(&into.port_type);
        let feeding = c.outputs_feeding(&into.to_node, &into.to_port);
        Some(
            taking
                .into_iter()
                .filter(|(t, _)| feeding.contains_key(t))
                .collect(),
        )
    }

    fn rows(&self, effects: &NodeEffects, cx: &App) -> Vec<Row> {
        let c = effects.controller();
        let fits = self.fits(effects);
        let inside_group = !c.path().is_empty();
        let all: Vec<CatalogueEntry> = c
            .catalogue_entries()
            .into_iter()
            .filter(|e| {
                (inside_group || !e.inside_groups)
                    && fits.as_ref().is_none_or(|f| f.contains_key(&e.node_type))
            })
            .collect();
        let (lua, plain): (Vec<_>, Vec<_>) = all.into_iter().partition(|e| e.lua);
        let nodes: Vec<CatalogueEntry> = plain.into_iter().chain(lua).collect();
        let snippets: Vec<Row> = if self.fitting() {
            Vec::new()
        } else {
            c.snippets()
                .into_iter()
                .map(|s| Row::Snippet {
                    title: s.title.clone().unwrap_or_else(|| s.name.clone()),
                    tier: s.tier,
                    name: s.name,
                    plugin: s.plugin.unwrap_or_default(),
                })
                .collect()
        };
        let chip = CHIPS.iter().find(|x| x.0 == self.chip);
        let in_chip = |e: &CatalogueEntry| match chip {
            None => true,
            Some(("all", ..)) => true,
            Some(("plugins", ..)) => !e.plugin.is_empty(),
            Some((_, _, cats)) => cats.contains(&e.category.as_str()),
        };
        let query = self.query();
        let matches = |t: &str| t.to_lowercase().contains(&query);
        let want_nodes = self.chip != "snippets";
        let want_snippets = self.chip == "all" || self.chip == "snippets";
        let node_row = |e: &CatalogueEntry, by_description| Row::Node {
            entry: e.clone(),
            by_description,
        };
        let mut out = Vec::new();
        if !query.is_empty() {
            let mut by_description = Vec::new();
            if want_nodes {
                for e in nodes.iter().filter(|e| in_chip(e)) {
                    if matches(&e.title) {
                        out.push(node_row(e, false));
                    } else if matches(&e.summary) {
                        by_description.push(node_row(e, true));
                    }
                }
            }
            if want_snippets {
                out.extend(snippets.into_iter().filter(|s| matches(s.title())));
            }
            out.extend(by_description);
            return out;
        }
        if self.fitting() {
            out.push(Row::Heading(self.fit_heading(cx)));
            out.extend(nodes.iter().map(|e| node_row(e, false)));
            return out;
        }
        if self.chip == "all" {
            let recent: Vec<&CatalogueEntry> = c
                .recent()
                .iter()
                .filter_map(|(t, _)| nodes.iter().find(|e| e.node_type == *t))
                .collect();
            if !recent.is_empty() {
                out.push(Row::Heading(tr(cx, "node-effects-recently-added")));
                out.extend(recent.into_iter().map(|e| node_row(e, false)));
            }
        }
        if want_nodes {
            let mut category = String::new();
            for e in nodes.iter().filter(|e| in_chip(e)) {
                if e.category != category {
                    category = e.category.clone();
                    out.push(Row::Heading(e.category_title.clone()));
                }
                out.push(node_row(e, false));
            }
        }
        if want_snippets {
            let mut tier: Option<String> = None;
            for s in snippets {
                let Row::Snippet {
                    tier: t, plugin, ..
                } = &s
                else {
                    continue;
                };
                let title = tier_title(cx, t, plugin);
                if tier.as_deref() != Some(title.as_str()) {
                    out.push(Row::Heading(if self.chip == "all" {
                        tr_args(cx, "node-effects-snippets-cae914be", &[&title])
                    } else {
                        title.clone()
                    }));
                    tier = Some(title);
                }
                out.push(s);
            }
        }
        out
    }

    fn fit_heading(&self, cx: &App) -> String {
        if let Some(f) = &self.from {
            return tr_args(
                cx,
                "node-effects-nodes-with-a-input-for",
                &[&type_title(cx, &f.port_type), &f.from_node, &f.from_port],
            );
        }
        let Some(w) = &self.into else {
            return String::new();
        };
        tr_args(
            cx,
            "node-effects-nodes-that-fit",
            &[&w.from_node, &w.from_port, &w.to_node, &w.to_port],
        )
    }

    fn trailing(
        &self,
        row: &Row,
        fits: Option<&std::collections::BTreeMap<String, String>>,
        cx: &App,
    ) -> String {
        let query = self.query();
        match row {
            Row::Heading(_) => String::new(),
            Row::Snippet { tier, plugin, .. } => {
                if query.is_empty() {
                    tr(cx, "node-effects-snippet-108a97f0")
                } else {
                    tr_args(
                        cx,
                        "node-effects-snippet-7f2dbff2",
                        &[&tier_title(cx, tier, plugin)],
                    )
                }
            }
            Row::Node {
                entry,
                by_description,
            } => {
                if let Some(f) = fits {
                    return format!("→ {}", f.get(&entry.node_type).cloned().unwrap_or_default());
                }
                if query.is_empty() {
                    return String::new();
                }
                let place = if entry.plugin.is_empty() {
                    entry.category_title.clone()
                } else {
                    tr_args(
                        cx,
                        "node-effects-plugin",
                        &[&entry.category_title, &entry.plugin],
                    )
                };
                if *by_description {
                    tr_args(cx, "node-effects-in-its-description", &[&place])
                } else {
                    place
                }
            }
        }
    }

    fn next_choosable(rows: &[Row], from: Option<usize>, down: bool) -> Option<usize> {
        let mut i = from.map_or(-1, |i| i as i64);
        loop {
            i += if down { 1 } else { -1 };
            if i < 0 || i as usize >= rows.len() {
                break;
            }
            if !matches!(rows[i as usize], Row::Heading(_)) {
                return Some(i as usize);
            }
        }
        from.filter(|f| *f < rows.len())
    }

    fn reset_current(&mut self, effects: &Entity<NodeEffects>, cx: &App) {
        let rows = self.rows(effects.read(cx), cx);
        self.current = Self::next_choosable(&rows, None, true);
        self.scroll.scroll_to_item(0);
    }

    /// Shift+Enter added a node: the popup stays for the next one, a step down and right.
    pub fn restart(&mut self, viewport: (f64, f64), effects: &Entity<NodeEffects>, cx: &App) {
        let base = self.at.unwrap_or((viewport.0 / 2.0, viewport.1 / 2.0));
        self.at = Some((base.0 + 24.0, base.1 + 24.0));
        self.from = None;
        self.search.set_text("");
        self.reset_current(effects, cx);
    }

    fn choose(
        &self,
        index: Option<usize>,
        keep_open: bool,
        effects: &Entity<NodeEffects>,
        cx: &App,
    ) -> AddPopupAction {
        let rows = self.rows(effects.read(cx), cx);
        match index.and_then(|i| rows.get(i)) {
            Some(Row::Node { entry, .. }) => AddPopupAction::Node {
                node_type: entry.node_type.clone(),
                keep_open,
            },
            Some(Row::Snippet {
                tier, name, plugin, ..
            }) => AddPopupAction::Snippet {
                tier: tier.clone(),
                name: if tier == "plugin" {
                    plugin.clone()
                } else {
                    name.clone()
                },
                keep_open,
            },
            _ => AddPopupAction::None,
        }
    }

    fn next_chip(&mut self, step: i64, effects: &Entity<NodeEffects>, cx: &App) {
        let chips = self.chips(effects.read(cx));
        let n = chips.len() as i64;
        let i = chips.iter().position(|c| c.0 == self.chip).unwrap_or(0) as i64;
        self.chip = chips[((i + step + n) % n) as usize].0;
        self.reset_current(effects, cx);
    }

    pub fn handle_key(
        &mut self,
        ks: &Keystroke,
        effects: &Entity<NodeEffects>,
        cx: &App,
    ) -> AddPopupAction {
        match self.search.handle_key(ks) {
            TextKey::Cancel => AddPopupAction::Close,
            TextKey::Edited => {
                self.reset_current(effects, cx);
                AddPopupAction::None
            }
            key @ (TextKey::Up | TextKey::Down) => {
                let rows = self.rows(effects.read(cx), cx);
                self.current = Self::next_choosable(&rows, self.current, key == TextKey::Down);
                if let Some(i) = self.current {
                    self.scroll.scroll_to_item(i);
                }
                AddPopupAction::None
            }
            TextKey::Accept => self.choose(self.current, ks.modifiers.shift, effects, cx),
            TextKey::Tab => {
                if !self.fitting() {
                    self.next_chip(if ks.modifiers.shift { -1 } else { 1 }, effects, cx);
                }
                AddPopupAction::None
            }
            TextKey::Moved | TextKey::Ignored => AddPopupAction::None,
        }
    }
}

fn marked(text: &str, query: &str, pal: &Pal) -> AnyElement {
    let lower = text.to_lowercase();
    let found = if query.is_empty() || lower.len() != text.len() {
        None
    } else {
        lower.find(query)
    };
    let Some(i) = found else {
        return div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(SharedString::from(text.to_owned()))
            .into_any_element();
    };
    let end = i + query.len();
    div()
        .flex()
        .flex_row()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(SharedString::from(text[..i].to_owned()))
        .child(
            div()
                .text_color(pal.accent)
                .child(SharedString::from(text[i..end].to_owned())),
        )
        .child(SharedString::from(text[end..].to_owned()))
        .into_any_element()
}

#[allow(clippy::too_many_lines)]
pub fn render(
    view: &mut NodeGraphView,
    viewport: (f64, f64),
    origin: Point<Pixels>,
    pal: &Pal,
    window: &mut Window,
    cx: &mut Context<NodeGraphView>,
) -> AnyElement {
    let effects = view.effects().clone();
    let Some(popup) = view.add.as_ref() else {
        return div().into_any_element();
    };
    let e = effects.read(cx);
    let rows = popup.rows(e, cx);
    let fits = popup.fits(e);
    let chips = popup.chips(e);
    let query = popup.query();
    let result_count = rows
        .iter()
        .filter(|r| !matches!(r, Row::Heading(_)))
        .count();
    let width = viewport.0.min(560.0);
    let height = viewport.1.min(420.0);
    let (x, y) = match popup.at {
        Some(p) => (
            p.0.min(viewport.0 - width).max(0.0),
            p.1.min(viewport.1 - height).max(0.0),
        ),
        None => (
            (viewport.0 - width) / 2.0,
            ((viewport.1 - height) / 3.0).max(0.0),
        ),
    };
    let lead = if let Some(f) = &popup.from {
        tr_args(cx, "node-effects-wired-from", &[&f.from_node, &f.from_port])
    } else if let Some(w) = &popup.into {
        tr_args(
            cx,
            "node-effects-inserts-between-and",
            &[&w.from_node, &w.from_port, &w.to_node, &w.to_port],
        )
    } else if !query.is_empty() {
        tr_count(
            cx,
            "node-effects-result-s-tab-next-category",
            result_count,
            &[],
        )
    } else if popup.at.is_some() {
        tr(cx, "node-effects-adds-at-the-pointer")
    } else {
        tr(cx, "node-effects-adds-at-the-centre")
    };
    let placeholder = tr(
        cx,
        if popup.into.is_some() {
            "node-effects-search-nodes-that-fit"
        } else {
            "node-effects-search-nodes-snippets-and-plugins"
        },
    );

    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .child(label(lead, pal.muted).whitespace_nowrap());
    if !popup.fitting() {
        for (id, title, _) in chips {
            let on = popup.chip == id;
            let raised = pal.raised;
            chip_row = chip_row.child(
                div()
                    .id(SharedString::from(format!("node-add-chip-{id}")))
                    .h(px(22.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(11.0))
                    .text_color(pal.text)
                    .when(on, |d| d.bg(pal.select))
                    .when(!on, move |d| d.hover(move |s| s.bg(raised)))
                    .cursor_pointer()
                    .child(SharedString::from(tr(cx, title)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let effects = this.effects().clone();
                            if let Some(a) = this.add.as_mut() {
                                a.chip = id;
                                a.reset_current(&effects, cx);
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
    }

    let mut list = div()
        .id("node-add-list")
        .flex_1()
        .h_full()
        .m(px(6.0))
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&popup.scroll);
    for (i, row) in rows.iter().enumerate() {
        match row {
            Row::Heading(t) => {
                list = list.child(
                    div()
                        .id(("node-add-row", i))
                        .h(px(24.0))
                        .flex_shrink_0()
                        .pl(px(8.0))
                        .pr(px(8.0))
                        .flex()
                        .items_center()
                        .text_size(px(11.0))
                        .text_color(pal.muted)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(t.clone())),
                );
            }
            _ => {
                let lit = popup.current == Some(i);
                let trailing = popup.trailing(row, fits.as_ref(), cx);
                let raised = pal.raised;
                let mut r = div()
                    .id(("node-add-row", i))
                    .h(px(30.0))
                    .flex_shrink_0()
                    .pl(px(18.0))
                    .pr(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(4.0))
                    .text_color(pal.text)
                    .when(lit, |d| d.bg(pal.select))
                    .when(!lit, move |d| d.hover(move |s| s.bg(raised)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(marked(row.title(), &query, pal)),
                    );
                if !trailing.is_empty() {
                    r = r.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(pal.muted)
                            .whitespace_nowrap()
                            .child(SharedString::from(trailing)),
                    );
                }
                list = list.child(r.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let effects = this.effects().clone();
                        let action = this.add.as_ref().map_or(AddPopupAction::None, |a| {
                            a.choose(Some(i), false, &effects, cx)
                        });
                        this.add_popup_action(action, cx);
                    }),
                ));
            }
        }
    }

    let current = popup.current.and_then(|i| rows.get(i));
    let preview = render_preview(current, &effects, pal, window, cx);

    let mut frame = div()
        .id("node-add-popup")
        .occlude()
        .w(px(width as f32))
        .h(px(height as f32))
        .flex()
        .flex_col()
        .bg(pal.panel)
        .border_1()
        .border_color(pal.line)
        .rounded(px(6.0))
        .text_size(px(BODY_SIZE))
        .text_color(pal.text)
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .p(px(10.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    text_field(
                        "node-add-search",
                        &popup.search,
                        true,
                        &placeholder,
                        false,
                        pal,
                    )
                    .w_full(),
                )
                .child(chip_row),
        )
        .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(pal.line))
        .child(
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(list)
                .child(div().w(px(1.0)).h_full().bg(pal.line))
                .child(preview),
        );
    if result_count == 0 {
        frame = frame.child(div().w_full().p(px(10.0)).text_color(pal.muted).child(
            SharedString::from(tr(
                cx,
                if popup.fitting() {
                    "node-effects-no-node-fits-this-wire"
                } else {
                    "node-effects-no-node-matches"
                },
            )),
        ));
    }
    let mut keys = div()
        .w_full()
        .p(px(8.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(10.0));
    for (key, text) in [
        ("↑↓", "node-effects-move"),
        ("Enter", "node-effects-add"),
        ("Shift+Enter", "node-effects-add-and-keep-open"),
        ("Esc", "node-effects-close-1793b949"),
    ] {
        keys = keys.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(keycap(key, pal))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(pal.muted)
                        .child(SharedString::from(tr(cx, text))),
                ),
        );
    }
    frame = frame
        .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(pal.line))
        .child(keys)
        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.add = None;
            cx.notify();
        }));

    deferred(
        anchored()
            .position(origin + point(px(x as f32), px(y as f32)))
            .child(frame),
    )
    .with_priority(1)
    .into_any_element()
}

fn render_preview(
    row: Option<&Row>,
    effects: &Entity<NodeEffects>,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let mut col = div()
        .id("node-add-preview")
        .w(px(240.0))
        .flex_shrink_0()
        .h_full()
        .overflow_y_scroll();
    let Some(row) = row else {
        return col.into_any_element();
    };
    let summary = match row {
        Row::Node { entry, .. } => entry.summary.clone(),
        Row::Snippet {
            tier, name, plugin, ..
        } => {
            let count = effects.read(cx).controller().snippet_node_count(tier, name);
            match tier.as_str() {
                "project" => tr_count(cx, "node-effects-saved-in-this-project-s", count, &[]),
                "user" => tr_count(cx, "node-effects-saved-in-your-library-its", count, &[]),
                _ => tr_count(
                    cx,
                    "node-effects-from-the-plugin-its-node",
                    count,
                    &[plugin],
                ),
            }
        }
        Row::Heading(_) => String::new(),
    };
    let mut inner = div()
        .p(px(12.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(row.title().to_owned())),
        )
        .child(code_spans(&summary, pal.muted, pal.raised, window));
    if let Row::Node { entry, .. } = row {
        let port = |name: &str, t: &str, output: bool| {
            div()
                .h(px(24.0))
                .mx(px(8.0))
                .flex()
                .when(output, |d| d.flex_row_reverse())
                .when(!output, |d| d.flex_row())
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .size(px(8.0))
                        .flex_shrink_0()
                        .rounded(px(4.0))
                        .bg(pal.port(t)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(pal.muted)
                        .when(output, |d| d.text_right())
                        .child(SharedString::from(name.to_owned())),
                )
        };
        let mut card = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(6.0))
            .bg(pal.raised)
            .border_1()
            .border_color(pal.line)
            .child(
                div()
                    .m(px(8.0))
                    .font_weight(FontWeight::BOLD)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(entry.title.clone())),
            )
            .child(div().w_full().h(px(1.0)).bg(pal.line));
        for (name, t) in &entry.inputs {
            card = card.child(port(name, t, false));
        }
        for (name, t) in &entry.outputs {
            card = card.child(port(name, t, true));
        }
        card = card.child(div().h(px(4.0)));
        inner = inner.child(card);
    }
    let _ = alpha;
    col = col.child(inner);
    col.into_any_element()
}
