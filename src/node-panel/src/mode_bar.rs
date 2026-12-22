use std::time::Instant;

use gpui::{
    Anchor, AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Subscription, Window, anchored, deferred, div, point, prelude::*, px, size,
};
use hikari_shell::CommandRegistry;

use crate::controller::ProblemItem;
use crate::graph_menus::{library_entries, pick_graph_source, preset_entries};
use crate::state::{COMMAND_NODE_EFFECTS, NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, tr, tr_args, tr_count};
use crate::widgets::{
    BorderPx as _, CONTROL_HEIGHT, Menu, MenuEntry, MenuItem, MenuKey, POPUP_RADIUS, Pal, RADIUS,
    TextInput, TextKey, alpha, button, combo, icon, label, menu_popup, popup_frame, primary_button,
    text_field, tool_button,
};

#[derive(Debug, Clone, PartialEq)]
enum Popover {
    Problems,
    Export(Vec<ProblemItem>),
    Rename,
    Replace(String),
}

const INPUT_BOX_GAP_BELOW_BAR: f32 = 8.0;

/// The bar over the dock area in Node effects mode: graph, style, seed, sources, problems and
/// Apply (`NodeModeBar.qml`). The window places it full width above the docks while
/// [`NodeEffects::mode_on`] holds.
pub struct NodeModeBarView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    seed: TextInput,
    seed_focused: bool,
    rename: TextInput,
    menu: Option<Menu>,
    popover: Option<Popover>,
    anchors: std::collections::HashMap<&'static str, Point<Pixels>>,
    _subscriptions: Vec<Subscription>,
}

impl NodeModeBarView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let effects = NodeEffects::of(window, cx);
        let focus = cx.focus_handle();
        let subscriptions = vec![
            cx.observe(&effects, |this, _, cx| {
                if !this.seed_focused {
                    this.seed
                        .set_text(this.effects.read(cx).controller().seed().to_string());
                }
                cx.notify();
            }),
            cx.on_blur(&focus, window, |this, _, cx| {
                if this.seed_focused {
                    this.finish_seed(cx);
                }
            }),
        ];
        let seed = effects.read(cx).controller().seed().to_string();
        Self {
            effects,
            focus,
            seed: TextInput::new(seed),
            seed_focused: false,
            rename: TextInput::new(""),
            menu: None,
            popover: None,
            anchors: std::collections::HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    fn editable(&self, cx: &App) -> bool {
        let c = self.effects.read(cx).controller();
        c.editable() && !c.newer_format()
    }

    fn finish_seed(&mut self, cx: &mut Context<Self>) {
        self.seed_focused = false;
        let current = self.effects.read(cx).controller().seed();
        if let Ok(n) = self.seed.trimmed().parse::<i64>()
            && n >= 0
            && n != current
        {
            self.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| c.set_seed(n, s));
            });
        }
        self.effects.update(cx, |e, cx| e.commit(cx));
        self.seed
            .set_text(self.effects.read(cx).controller().seed().to_string());
        cx.notify();
    }

    fn karaoke_lines(&self, n: usize, cx: &App) -> String {
        if self.effects.read(cx).controller().typesetting() {
            if n == 1 {
                tr(cx, "node-effects-1-selected-line")
            } else {
                tr_count(cx, "node-effects-selected-lines", n, &[])
            }
        } else if n == 1 {
            tr(cx, "node-effects-1-karaoke-line")
        } else {
            tr_count(cx, "node-effects-karaoke-lines", n, &[])
        }
    }

    fn graph_menu_entries(&self, cx: &App) -> Vec<MenuEntry> {
        let c = self.effects.read(cx).controller();
        let editable = self.editable(cx);
        let has_graph = c.has_graph();
        let library = library_entries(c, false, cx);
        let library_empty =
            c.library().iter().all(|t| t.graphs.is_empty()) && c.plugin_library().is_empty();
        let mut out = vec![
            MenuItem::new("new", tr(cx, "node-effects-new-graph"))
                .icon("add")
                .enabled(c.editable())
                .entry(),
            MenuEntry::Submenu {
                icon: Some("node-editor"),
                text: tr(cx, "node-effects-from-a-preset"),
                enabled: c.editable(),
                entries: preset_entries(cx),
            },
            MenuEntry::Submenu {
                icon: Some("node-library"),
                text: tr(cx, "node-effects-from-the-library"),
                enabled: c.editable() && !library_empty,
                entries: library,
            },
            MenuEntry::Separator,
            MenuItem::new("rename", tr(cx, "node-effects-rename-194fe08b"))
                .icon("edit")
                .enabled(c.current().is_some() && editable)
                .entry(),
            MenuItem::new("duplicate", tr(cx, "node-effects-duplicate"))
                .icon("duplicate")
                .enabled(has_graph && c.editable())
                .entry(),
        ];
        if !c.has_project_library() {
            out.push(
                MenuItem::new("save:user", tr(cx, "node-effects-save-to-the-library"))
                    .icon("save-as")
                    .enabled(has_graph)
                    .entry(),
            );
        }
        out.extend([
            MenuEntry::Submenu {
                icon: Some("save-as"),
                text: tr(cx, "node-effects-save-to-the-library"),
                enabled: has_graph && c.has_project_library(),
                entries: vec![
                    MenuItem::new("save:project", tr(cx, "node-effects-this-project"))
                        .icon("save-as")
                        .entry(),
                    MenuItem::new("save:user", tr(cx, "node-effects-yours"))
                        .icon("save-as")
                        .entry(),
                ],
            },
            MenuEntry::Submenu {
                icon: Some("export"),
                text: tr(cx, "node-effects-export-as-template-lines"),
                enabled: has_graph && c.editable(),
                entries: vec![
                    MenuItem::new("export:karaok", tr(cx, "node-effects-karaok-templates"))
                        .icon("export")
                        .entry(),
                    MenuItem::new(
                        "export:stock",
                        tr(cx, "node-effects-aegisub-3-2-2-templates"),
                    )
                    .icon("export")
                    .entry(),
                ],
            },
            MenuEntry::Separator,
            MenuItem::new("delete", tr(cx, "node-effects-delete-graph"))
                .icon("delete")
                .enabled(c.current().is_some() && c.editable())
                .entry(),
        ]);
        out
    }

    fn apply_menu_entries(&self, cx: &App) -> Vec<MenuEntry> {
        let c = self.effects.read(cx).controller();
        let mut out = Vec::new();
        if !c.typesetting() {
            out.push(
                MenuItem::new(
                    "apply:every",
                    tr(cx, "node-effects-apply-to-every-karaoke-line"),
                )
                .icon("karaoke")
                .entry(),
            );
        }
        out.push(
            MenuItem::new(
                "apply:selected",
                tr(cx, "node-effects-apply-to-the-selected-lines"),
            )
            .icon("select-lines")
            .enabled(c.can_apply_selected())
            .entry(),
        );
        let has_video = self
            .effects
            .read(cx)
            .media(cx)
            .is_some_and(|media| media.read(cx).timeline().video_path().is_some());
        out.push(
            MenuItem::new(
                "apply:playhead",
                tr(cx, "node-effects-apply-to-the-line-at"),
            )
            .icon("play-line")
            .enabled(has_video)
            .entry(),
        );
        out
    }

    fn pick(&mut self, id: &str, cx: &mut Context<Self>) {
        let effects = self.effects.clone();
        match id {
            "new" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.new_graph(s));
                    e.request(NodeEffectsEvent::FocusGraph, cx);
                });
            }
            "rename" => {
                self.rename = TextInput::selected_all(self.effects.read(cx).controller().name());
                self.popover = Some(Popover::Rename);
            }
            "duplicate" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.duplicate_graph(s));
                });
            }
            "delete" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.delete_graph(s));
                });
            }
            "apply:every" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.apply_to_every(s));
                });
            }
            "apply:selected" => {
                effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| c.apply(true, s));
                });
            }
            "apply:playhead" => {
                let ms = effects
                    .read(cx)
                    .media(cx)
                    .map_or(-1, |media| media.read(cx).position_ms(Instant::now()));
                if ms >= 0 {
                    effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| c.apply_at(ms, s));
                    });
                }
            }
            _ => {
                if let Some(tier) = id.strip_prefix("save:") {
                    self.save_to_library(tier, cx);
                } else if let Some(kind) = id.strip_prefix("export:") {
                    let karaok = kind == "karaok";
                    let result = effects.update(cx, |e, cx| {
                        e.edit(cx, |c, s| c.export_as_template(karaok, s))
                    });
                    if let Some(r) = result
                        && !r.blockers.is_empty()
                    {
                        self.popover = Some(Popover::Export(r.blockers));
                    }
                } else {
                    pick_graph_source(&effects, id, cx);
                }
            }
        }
        cx.notify();
    }

    fn save_to_library(&mut self, tier: &str, cx: &mut Context<Self>) {
        let c = self.effects.read(cx).controller();
        if c.library_holds(tier, &c.name()) {
            self.popover = Some(Popover::Replace(tier.to_owned()));
            return;
        }
        let tier = tier.to_owned();
        self.effects.update(cx, |e, cx| {
            e.edit(cx, |c, s| c.save_to_library(&tier, s));
        });
    }

    fn rename_problem(&self, cx: &App) -> String {
        let c = self.effects.read(cx).controller();
        if self.rename.text == c.name() {
            String::new()
        } else {
            c.graph_name_problem(&self.rename.text)
                .map(|p| tr(cx, p.message_id()))
                .unwrap_or_default()
        }
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let name = self.effects.read(cx).controller().name();
        let text = self.rename.text.clone();
        if !self.rename_problem(cx).is_empty() {
            return;
        }
        self.popover = None;
        if text != name {
            self.effects.update(cx, |e, cx| {
                e.edit(cx, |c, s| c.rename_graph(&text, s));
            });
        }
        cx.notify();
    }

    fn open_menu(
        &mut self,
        key: &'static str,
        entries: Vec<MenuEntry>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.popover = None;
        self.menu = Some(Menu::new(key, entries, at));
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if let Some(m) = self.menu.as_mut() {
            match m.handle_key(ks) {
                MenuKey::Close => self.menu = None,
                MenuKey::Pick(id) => {
                    let key = m.key;
                    self.menu = None;
                    self.pick_from(key, &id, cx);
                }
                MenuKey::Handled => {}
            }
        } else if self.popover == Some(Popover::Rename) {
            match self.rename.handle_key_with_clipboard(ks, cx) {
                TextKey::Accept => self.finish_rename(cx),
                TextKey::Cancel => self.popover = None,
                _ => {}
            }
        } else if self.popover.is_some() && ks.key == "escape" {
            self.popover = None;
        } else if self.seed_focused {
            match ks.key.as_str() {
                "enter" | "escape" | "tab" => self.finish_seed(cx),
                _ => {
                    let before = self.seed.text.clone();
                    self.seed.handle_key_with_clipboard(ks, cx);
                    if !self.seed.text.chars().all(|ch| ch.is_ascii_digit()) {
                        self.seed.set_text(before);
                    }
                }
            }
        } else if !dispatch_global_key(ks, window, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pick_from(&mut self, key: &'static str, id: &str, cx: &mut Context<Self>) {
        match key {
            "graph-box" => {
                if let Ok(i) = id.parse::<usize>() {
                    let graphs = self.effects.read(cx).controller().graphs();
                    if let Some(g) = graphs.get(i) {
                        let line = g.line;
                        self.effects.update(cx, |e, cx| {
                            e.edit(cx, |c, s| c.set_current(line, s));
                        });
                    }
                }
            }
            "style-box" => {
                let styles = self.effects.read(cx).controller_styles(cx);
                let pick = id.parse::<usize>().ok();
                self.effects.update(cx, |e, cx| {
                    e.edit(cx, |c, s| match pick {
                        Some(0) | None => c.set_all_styles(true, s),
                        Some(i) => {
                            c.set_all_styles(false, s);
                            if let Some(st) = styles.get(i - 1) {
                                c.set_style(st, s);
                            }
                        }
                    });
                });
            }
            _ => self.pick(id, cx),
        }
    }

    fn render_problems(
        &self,
        problems: &[ProblemItem],
        pal: &Pal,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_error = problems.iter().any(|p| p.severity == "error");
        let heading = if has_error {
            tr_count(
                cx,
                "node-effects-problem-s-apply-waits-until",
                problems.len(),
                &[],
            )
        } else {
            tr_count(cx, "node-effects-problem-s", problems.len(), &[])
        };
        let mut col = popup_frame(pal)
            .bg(pal.panel)
            .occlude()
            .w(px(420.0))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .ml(px(8.0))
                    .mb(px(4.0))
                    .text_color(pal.muted)
                    .child(SharedString::from(heading)),
            );
        for (i, p) in problems.iter().enumerate() {
            let (role, colour) = match p.severity.as_str() {
                "error" => ("notice-error", pal.danger),
                "info" => ("notice-info", pal.accent),
                _ => ("notice-warning", pal.warning),
            };
            let place = if p.port.is_empty() {
                p.node.clone()
            } else {
                format!("{} · {}", p.node, p.port)
            };
            let mut message = p.message.clone();
            if let Some(f) = message.get(..1) {
                message = f.to_uppercase() + &message[1..];
            }
            let node = p.view_node.clone();
            let hover = pal.hover;
            col = col.child(
                div()
                    .id(("node-problem", i))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .mt(px(1.0))
                            .child(icon(role, 14.0, colour, colour, window, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .when(!place.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(SharedString::from(place)),
                                )
                            })
                            .child(
                                div()
                                    .text_color(pal.muted)
                                    .child(SharedString::from(message)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.popover = None;
                        this.choose_problem(&node, cx);
                    })),
            );
        }
        col.into_any_element()
    }

    fn choose_problem(&mut self, node: &str, cx: &mut Context<Self>) {
        if node.is_empty() {
            return;
        }
        let node = node.to_owned();
        self.effects.update(cx, |e, cx| {
            e.controller_mut(cx).set_selection(vec![node.clone()]);
            e.request(NodeEffectsEvent::Changed, cx);
            e.request(NodeEffectsEvent::CentreOn(node), cx);
        });
    }

    fn render_popover(
        &self,
        pal: &Pal,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pop = self.popover.as_ref()?;
        let (content, at, corner): (AnyElement, Point<Pixels>, Anchor) = match pop {
            Popover::Problems => (
                self.render_problems(
                    &self.effects.read(cx).controller().problems(),
                    pal,
                    window,
                    cx,
                ),
                self.anchors.get("problems").copied().unwrap_or_default() + point(px(0.0), px(4.0)),
                Anchor::TopRight,
            ),
            Popover::Export(blockers) => {
                let mut col = popup_frame(pal)
                    .bg(pal.panel)
                    .occlude()
                    .w(px(420.0))
                    .p(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(tr(
                                cx,
                                "node-effects-these-nodes-have-no-form",
                            ))),
                    );
                for (i, b) in blockers.iter().enumerate() {
                    let node = b.view_node.clone();
                    let hover = pal.hover;
                    col = col.child(
                        div()
                            .id(("node-export-blocker", i))
                            .w_full()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .child(SharedString::from(format!("{}:", b.node))),
                            )
                            .child(SharedString::from(b.message.clone()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.popover = None;
                                this.choose_problem(&node, cx);
                            })),
                    );
                }
                (
                    col.into_any_element(),
                    self.anchors.get("graph-menu").copied().unwrap_or_default(),
                    Anchor::TopLeft,
                )
            }
            Popover::Rename => {
                let problem = self.rename_problem(cx);
                let error = !problem.is_empty();
                let line = if error {
                    problem
                } else {
                    tr(cx, "node-effects-graph-name")
                };
                let window_width = f32::from(window.viewport_size().width);
                let width = (window_width - 48.0).clamp(360.0, 600.0);
                let top = self.anchors.get("bar").copied().unwrap_or_default().y;
                (
                    div()
                        .w(px(width))
                        .p(px(5.0))
                        .flex()
                        .flex_col()
                        .bg(pal.panel)
                        .border_1()
                        .border_color(pal.line)
                        .rounded(px(POPUP_RADIUS))
                        .when(!pal.high_contrast, |d| {
                            d.shadow(vec![BoxShadow {
                                color: gpui::hsla(0.0, 0.0, 0.0, 0.25),
                                offset: point(px(0.0), px(2.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(0.0),
                                inset: false,
                            }])
                        })
                        .occlude()
                        .child(
                            div()
                                .h(px(30.0))
                                .px(px(6.0))
                                .flex()
                                .items_center()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(SharedString::from(tr(cx, "node-effects-rename-6e69cb43"))),
                        )
                        .child(
                            div()
                                .id("node-rename-graph")
                                .h(px(28.0))
                                .pl(px(13.0))
                                .flex()
                                .items_center()
                                .rounded(px(RADIUS))
                                .bg(pal.field)
                                .border_1()
                                .border_color(if error { pal.danger } else { pal.accent })
                                .cursor_text()
                                .child(self.rename.render(true, "", pal.text, pal)),
                        )
                        .child(
                            div()
                                .py(px(4.0))
                                .pl(px(6.0))
                                .pr(px(6.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(if error { pal.danger } else { pal.muted })
                                .child(if error {
                                    icon("notice-error", 16.0, pal.danger, pal.danger, window, cx)
                                } else {
                                    div().into_any_element()
                                })
                                .child(div().flex_1().min_w_0().child(SharedString::from(line))),
                        )
                        .into_any_element(),
                    point(
                        px(((window_width - width) / 2.0).round()),
                        top + px(INPUT_BOX_GAP_BELOW_BAR),
                    ),
                    Anchor::TopLeft,
                )
            }
            Popover::Replace(tier) => {
                let name = self.effects.read(cx).controller().name();
                let text = if tier == "project" {
                    tr_args(cx, "node-effects-replace-in-this-project-s", &[&name])
                } else {
                    tr_args(cx, "node-effects-replace-in-your-library", &[&name])
                };
                let tier = tier.clone();
                (
                    popup_frame(pal)
                        .bg(pal.panel)
                        .occlude()
                        .w(px(360.0))
                        .p(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(8.0))
                                .items_center()
                                .child(icon(
                                    "notice-warning",
                                    16.0,
                                    pal.warning,
                                    pal.warning,
                                    window,
                                    cx,
                                ))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(
                                    SharedString::from(tr(cx, "node-effects-save-to-the-library")),
                                )),
                        )
                        .child(SharedString::from(text))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    button(
                                        "node-replace",
                                        tr(cx, "node-effects-replace"),
                                        false,
                                        false,
                                        true,
                                        pal,
                                    )
                                    .text_color(pal.danger)
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.popover = None;
                                            let tier = tier.clone();
                                            this.effects.update(cx, |e, cx| {
                                                e.edit(cx, |c, s| c.save_to_library(&tier, s));
                                            });
                                        },
                                    )),
                                )
                                .child(
                                    button(
                                        "node-replace-cancel",
                                        tr(cx, "node-effects-cancel"),
                                        true,
                                        false,
                                        true,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.popover = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .into_any_element(),
                    self.anchors.get("graph-menu").copied().unwrap_or_default(),
                    Anchor::TopLeft,
                )
            }
        };
        let content = div()
            .child(content)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.popover = None;
                cx.notify();
            }));
        Some(
            deferred(
                anchored()
                    .position(at)
                    .anchor(corner)
                    .snap_to_window_with_margin(px(8.0))
                    .child(content),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn anchor_probe(
        &self,
        key: &'static str,
        corner: Anchor,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity().downgrade();
        gpui::canvas(
            move |b, _, cx| {
                let at = b.corner(corner);
                let _ = view.update(cx, |this, _| {
                    this.anchors.insert(key, at);
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl NodeEffects {
    /// The current file's styles, as the mode bar's Style box lists them.
    pub fn controller_styles(&self, cx: &App) -> Vec<String> {
        self.document(cx)
            .map(|d| self.controller().styles(d))
            .unwrap_or_default()
    }
}

impl EventEmitter<()> for NodeModeBarView {}

impl Focusable for NodeModeBarView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NodeModeBarView {
    #[allow(clippy::too_many_lines)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = Pal::of(cx);
        let editable = self.editable(cx);
        let e = self.effects.read(cx);
        let c = e.controller();
        let has_graph = c.has_graph();
        let graphs = c.graphs();
        let name = c.name();
        let typesetting = c.typesetting();
        let styles = e.controller_styles(cx);
        let all_styles = c.all_styles();
        let style = c.style();
        let chosen = c.chosen_count();
        let applying = c.applying().is_some();
        let can_apply = c.can_apply();
        let problems = c.problems();
        let newer = c.newer_format();
        let export_notice = c.export_notice();
        let last = c.last_apply().cloned();
        let current = c.current();
        let available = e.has_document();

        let mut row = div()
            .w_full()
            .h(px(36.0))
            .px(px(8.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(icon("node-editor", 16.0, pal.text, pal.accent, window, cx))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .whitespace_nowrap()
                    .child(SharedString::from(tr(cx, "node-effects-node-effects"))),
            );
        if graphs.is_empty() {
            row = row.child(label(tr(cx, "node-effects-no-graph"), pal.muted));
        } else {
            let names: Vec<String> = graphs.iter().map(|g| g.name.clone()).collect();
            let at = graphs.iter().position(|g| Some(g.line) == current);
            let open = self.menu.as_ref().is_some_and(|m| m.key == "graph-box");
            row = row.child(
                div()
                    .relative()
                    .flex()
                    .child(
                        combo("node-graph-box", name.clone(), 180.0, true, open, &pal)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let bounds = Bounds::new(
                                        this.anchors.get("graph-box").copied().unwrap_or_default(),
                                        size(px(180.0), px(CONTROL_HEIGHT)),
                                    );
                                    this.popover = None;
                                    this.menu = Some(Menu::combo_list(
                                        "graph-box",
                                        names.iter().cloned(),
                                        bounds,
                                        at,
                                    ));
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(self.anchor_probe("graph-box", Anchor::TopLeft, cx)),
            );
        }
        let graph_menu_open = self.menu.as_ref().is_some_and(|m| m.key == "graph-menu");
        row = row.child(
            div()
                .relative()
                .flex()
                .child(
                    tool_button(
                        "node-graph-menu",
                        "panel-menu",
                        None,
                        available,
                        graph_menu_open,
                        &pal,
                        window,
                        cx,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            if !this.effects.read(cx).has_document() {
                                return;
                            }
                            let entries = this.graph_menu_entries(cx);
                            let at = this.anchors.get("graph-menu").copied().unwrap_or_default();
                            this.open_menu("graph-menu", entries, at, cx);
                        }),
                    ),
                )
                .child(self.anchor_probe("graph-menu", Anchor::BottomLeft, cx)),
        );
        if has_graph {
            row = row.child(div().w(px(1.0)).h(px(20.0)).bg(pal.line));
            if !typesetting {
                let shown = if all_styles {
                    tr(cx, "node-effects-all-styles-47cacef4")
                } else {
                    style.clone()
                };
                let mut items = vec![tr(cx, "node-effects-all-styles-47cacef4")];
                items.extend(styles.iter().cloned());
                let at = if all_styles {
                    Some(0)
                } else {
                    styles.iter().position(|s| *s == style).map(|i| i + 1)
                };
                let open = self.menu.as_ref().is_some_and(|m| m.key == "style-box");
                row = row
                    .child(label(tr(cx, "node-effects-style"), pal.text))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .child(
                                combo("node-style-box", shown, 130.0, editable, open, &pal).when(
                                    editable,
                                    |d| {
                                        d.on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                                cx.stop_propagation();
                                                let bounds = Bounds::new(
                                                    this.anchors
                                                        .get("style-box")
                                                        .copied()
                                                        .unwrap_or_default(),
                                                    size(px(130.0), px(CONTROL_HEIGHT)),
                                                );
                                                this.popover = None;
                                                this.menu = Some(Menu::combo_list(
                                                    "style-box",
                                                    items.iter().cloned(),
                                                    bounds,
                                                    at,
                                                ));
                                                cx.notify();
                                            }),
                                        )
                                    },
                                ),
                            )
                            .child(self.anchor_probe("style-box", Anchor::TopLeft, cx)),
                    );
            }
            row = row
                .child(label(tr(cx, "node-effects-seed"), pal.text))
                .child(
                    div().w(px(80.0)).flex_shrink_0().child(
                        text_field("node-seed", &self.seed, self.seed_focused, "", &pal)
                            .w_full()
                            .when(editable, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.seed_focused = true;
                                        this.seed = TextInput::selected_all(this.seed.text.clone());
                                        window.focus(&this.focus, cx);
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
                )
                .child(
                    tool_button(
                        "node-new-graph-seed",
                        "refresh",
                        None,
                        editable,
                        false,
                        &pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.with_document(cx, |c, s| c.new_seed(s));
                            e.commit(cx);
                        });
                    })),
                )
                .child(
                    button(
                        "node-sources",
                        tr_count(cx, "node-effects-sources-chosen-line-s", chosen, &[]),
                        false,
                        true,
                        true,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.request(NodeEffectsEvent::SourcesRequested, cx)
                        });
                    })),
                );
        }
        row = row.child(div().flex_1());
        if let Some(a) = &last {
            let text = if a.changed_meanwhile {
                tr(cx, "node-effects-the-file-changed-while-applying")
            } else if a.failed {
                tr(cx, "node-effects-apply-stopped-with-a-problem")
            } else {
                let ms = if a.ms < 10.0 {
                    format!("{:.1}", a.ms)
                } else {
                    format!("{}", a.ms.round())
                };
                tr_count(
                    cx,
                    "node-effects-applied-lines-from-in",
                    a.lines,
                    &[
                        &self.karaoke_lines(a.sources, cx),
                        &tr_args(cx, "node-effects-ms-128e54c8", &[&ms]),
                    ],
                )
            };
            row = row.child(
                div()
                    .max_w(px(320.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if a.failed { pal.danger } else { pal.muted })
                    .child(SharedString::from(text)),
            );
            if a.changed_meanwhile {
                row = row.child(
                    button(
                        "node-apply-again",
                        tr(cx, "node-effects-apply-again"),
                        false,
                        true,
                        !applying,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.edit(cx, |c, s| c.apply_again(s));
                        });
                    })),
                );
            }
        }
        if has_graph {
            let count = problems.len();
            let has_error = problems.iter().any(|p| p.severity == "error");
            let has_warning = problems
                .iter()
                .any(|p| p.severity == "warning" || p.severity.is_empty());
            let colour = if has_error {
                pal.danger
            } else if has_warning {
                pal.warning
            } else {
                pal.accent
            };
            let role = if has_error {
                "notice-error"
            } else if has_warning {
                "notice-warning"
            } else {
                "notice-info"
            };
            let text = match count {
                0 => tr(cx, "node-effects-no-problems"),
                1 => tr(cx, "node-effects-1-problem"),
                n => tr_count(cx, "node-effects-problems-0b2e6b50", n, &[]),
            };
            let down = self.popover == Some(Popover::Problems);
            let hover = pal.hover;
            let mut pill = div()
                .id("node-problems")
                .relative()
                .h(px(CONTROL_HEIGHT))
                .px(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .rounded(px(CONTROL_HEIGHT / 2.0))
                .bg(if down { pal.pressed } else { pal.raised })
                .when(count > 0, |d| d.border_px(px(1.0)).border_color(colour))
                .when(count > 0, |d| {
                    d.child(icon(role, 14.0, colour, colour, window, cx))
                })
                .child(label(text, if count > 0 { colour } else { pal.text }))
                .child(self.anchor_probe("problems", Anchor::BottomRight, cx));
            if count > 0 {
                pill = pill
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.menu = None;
                            this.popover = if this.popover == Some(Popover::Problems) {
                                None
                            } else {
                                Some(Popover::Problems)
                            };
                            cx.notify();
                        }),
                    );
            }
            row = row.child(pill);
        }
        let arrow_enabled = has_graph && editable && !applying;
        row = row.child(
            div()
                .relative()
                .flex()
                .flex_row()
                .child(
                    primary_button(
                        "node-apply",
                        tr(cx, "node-effects-apply"),
                        can_apply,
                        false,
                        &pal,
                    )
                    .rounded_r(px(0.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.edit(cx, |c, s| c.apply(false, s));
                        });
                    })),
                )
                .child(
                    primary_button("node-apply-arrow", "⌄", arrow_enabled, !can_apply, &pal)
                        .relative()
                        .w(px(24.0))
                        .min_w(px(24.0))
                        .px(px(4.0))
                        .rounded_l(px(0.0))
                        .when(arrow_enabled && can_apply, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(px(5.0))
                                    .bottom(px(5.0))
                                    .w(px(1.0))
                                    .bg(if pal.high_contrast {
                                        pal.on_accent
                                    } else {
                                        alpha(pal.on_accent, 0.4)
                                    }),
                            )
                        })
                        .when(arrow_enabled, |d| {
                            d.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    let entries = this.apply_menu_entries(cx);
                                    let at = this.anchors.get("apply").copied().unwrap_or_default();
                                    this.popover = None;
                                    this.menu = Some(
                                        Menu::new("apply-menu", entries, at)
                                            .hung_from(gpui::Anchor::TopRight),
                                    );
                                    cx.notify();
                                }),
                            )
                        }),
                )
                .child(self.anchor_probe("apply", Anchor::BottomRight, cx)),
        );
        row = row.child(
            tool_button("node-leave", "exit", None, true, false, &pal, window, cx).on_click(
                |_: &ClickEvent, window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        COMMAND_NODE_EFFECTS,
                        &serde_json::Value::Null,
                        Some(window),
                        cx,
                    );
                },
            ),
        );

        let mut col = div()
            .id("node-mode-bar")
            .w_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .text_color(pal.text)
            .track_focus(&self.focus)
            .child(self.anchor_probe("bar", Anchor::TopLeft, cx))
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if this.seed_focused {
                        this.finish_seed(cx);
                    }
                }),
            )
            .child(row)
            .child(div().w_full().h(px(1.0)).bg(pal.line));
        let notice = |text: String, dismiss: bool, this: &Self, cx: &mut Context<Self>| {
            let mut r = div()
                .w_full()
                .p(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(icon(
                    "notice-info",
                    16.0,
                    pal.accent,
                    pal.accent,
                    window,
                    cx,
                ))
                .child(div().flex_1().child(SharedString::from(text)));
            if dismiss {
                r = r.child(
                    button(
                        "node-export-notice-dismiss",
                        tr(cx, "node-effects-dismiss"),
                        false,
                        true,
                        true,
                        &pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.controller_mut(cx).dismiss_export_notice();
                            e.request(NodeEffectsEvent::Changed, cx);
                        });
                    })),
                );
            }
            let _ = this;
            r
        };
        let mut shown_notice = false;
        if newer {
            col = col.child(notice(
                tr(cx, "node-effects-this-graph-was-saved-by"),
                false,
                self,
                cx,
            ));
            shown_notice = true;
        } else if let Some(lines) = export_notice {
            col = col.child(notice(
                tr_count(cx, "node-effects-exported-template-line-s-text", lines, &[]),
                true,
                self,
                cx,
            ));
            shown_notice = true;
        }
        if shown_notice {
            col = col.child(div().w_full().h(px(1.0)).bg(pal.line));
        }
        if let Some(m) = &self.menu {
            let key = m.key;
            col = col.child(menu_popup(
                m,
                &pal,
                window,
                cx,
                |v: &mut Self| &mut v.menu,
                move |this, id, _, cx| {
                    this.pick_from(key, id, cx);
                },
            ));
        }
        if let Some(p) = self.render_popover(&pal, window, cx) {
            col = col.child(p);
        }
        col
    }
}
