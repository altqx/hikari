use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, Pixels, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use hikari_dock::{BasePanel, Panel, PanelEvent};
use hikari_settings::WindowId;
use hikari_shell::{LineLoop, WorkspaceHandle, active_shell_window, shell_window_of};
use hikari_subtitle::LineId;
use hikari_theme::ui_font::{UiFont, UiFontStyled as _};

use crate::controller::SourceLineRow;
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, tr, tr_args, tr_count};
use crate::widgets::{
    BorderPx as _, CONTROL_HEIGHT, Menu, MenuKey, Pal, RADIUS, TextInput, TextKey, alpha,
    bounds_probe, button, combo, icon, menu_popup, text_field, tool_button,
};

pub const PANEL_NODE_SOURCES: &str = "NodeSources";

/// `h:mm:ss.cc`, as the Source lines list shows times.
pub fn line_time(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        (cs / 6000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

/// The Source lines panel: the run's preview lines and the karaoke lines a graph applies to
/// (`NodeSourceLines.qml`).
pub struct NodeSourcesView {
    shell: WindowId,
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    filter: TextInput,
    filter_focused: bool,
    style_filter: String,
    chosen_only: bool,
    anchor_row: Option<usize>,
    line_loop: LineLoop,
    menu: Option<Menu>,
    style_box: Rc<Cell<Bounds<Pixels>>>,
    list_scroll: UniformListScrollHandle,
    preview_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for NodeSourcesView {}

impl NodeSourcesView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let shell = shell_window_of(window.window_handle().window_id(), cx)
            .unwrap_or_else(|| active_shell_window(cx));
        let effects = NodeEffects::global(cx);
        let line_loop = LineLoop::new(shell);
        let mut subscriptions =
            vec![
                cx.subscribe(&effects, |this, _, event: &NodeEffectsEvent, cx| {
                    if *event == NodeEffectsEvent::Changed {
                        this.follow_loop(cx);
                        cx.notify();
                    }
                }),
            ];
        subscriptions.extend(line_loop.redraw_on_change(cx));
        Self {
            shell,
            effects,
            focus: cx.focus_handle(),
            filter: TextInput::new(""),
            filter_focused: false,
            style_filter: String::new(),
            chosen_only: false,
            anchor_row: None,
            line_loop,
            menu: None,
            style_box: Rc::default(),
            list_scroll: UniformListScrollHandle::new(),
            preview_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn all_rows(&self, cx: &App) -> Vec<SourceLineRow> {
        let e = self.effects.read(cx);
        e.document(cx)
            .map(|d| e.controller().sources(d))
            .unwrap_or_default()
    }

    fn styles(rows: &[SourceLineRow]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in rows {
            if !out.contains(&r.style) {
                out.push(r.style.clone());
            }
        }
        out
    }

    fn rows(&self, cx: &App) -> Vec<SourceLineRow> {
        let q = self.filter.trimmed().to_lowercase();
        self.all_rows(cx)
            .into_iter()
            .filter(|r| {
                (self.style_filter.is_empty() || r.style == self.style_filter)
                    && (!self.chosen_only || r.chosen)
                    && (q.is_empty()
                        || r.text.to_lowercase().contains(&q)
                        || r.actor.to_lowercase().contains(&q)
                        || line_time(r.start_ms).contains(&q))
            })
            .collect()
    }

    fn pick(&mut self, row: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let Some(id) = rows.get(row).map(|r| r.line) else {
            return;
        };
        let selection: Vec<LineId> = if modifiers.shift && self.anchor_row.is_some() {
            let a = self.anchor_row.unwrap_or(row);
            let (from, to) = (a.min(row), a.max(row));
            rows[from..=to.min(rows.len() - 1)]
                .iter()
                .map(|r| r.line)
                .collect()
        } else if modifiers.control {
            let mut chosen = self.effects.read(cx).controller().source_selection();
            if let Some(at) = chosen.iter().position(|x| *x == id) {
                chosen.remove(at);
            } else {
                chosen.push(id);
            }
            self.anchor_row = Some(row);
            chosen
        } else {
            self.anchor_row = Some(row);
            vec![id]
        };
        self.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, s| {
                c.set_source_selection(&selection);
                c.set_source(id, s);
            });
        });
        self.list_scroll
            .scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn tick_current(&mut self, cx: &mut Context<Self>) {
        let source = self.effects.read(cx).controller().source();
        let picked: Vec<SourceLineRow> = self
            .rows(cx)
            .into_iter()
            .filter(|r| r.selected || Some(r.line) == source)
            .collect();
        if picked.is_empty() {
            return;
        }
        let on = !picked.iter().all(|r| r.chosen);
        let ids: Vec<LineId> = picked.iter().map(|r| r.line).collect();
        self.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, s| c.set_chosen(&ids, on, s));
        });
    }

    fn source_span(&self, cx: &App) -> Option<(i64, i64)> {
        let e = self.effects.read(cx);
        let doc = e.document(cx)?;
        e.controller().source()?;
        Some((
            e.controller().source_start_ms(doc),
            e.controller().source_end_ms(doc),
        ))
    }

    fn loop_source(&mut self, cx: &mut Context<Self>) {
        if let Some(span) = self.source_span(cx) {
            self.line_loop.start(span, cx);
        }
    }

    fn shows_its_windows_document(&self, cx: &App) -> bool {
        cx.try_global::<WorkspaceHandle>().is_none_or(|workspace| {
            let own = workspace.0.read(cx).active_session_in(self.shell);
            self.effects.read(cx).session_entity() == own.as_ref()
        })
    }

    fn follow_loop(&mut self, cx: &mut Context<Self>) {
        if !self.shows_its_windows_document(cx) {
            return;
        }
        let span = self.source_span(cx);
        self.line_loop.follow(span, cx);
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if let Some(m) = self.menu.as_mut() {
            match m.handle_key(ks) {
                MenuKey::Close => self.menu = None,
                MenuKey::Pick(id) => {
                    self.menu = None;
                    self.pick_style(&id, cx);
                }
                MenuKey::Handled => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.filter_focused {
            match self.filter.handle_key_with_clipboard(ks, cx) {
                TextKey::Cancel | TextKey::Accept => self.filter_focused = false,
                TextKey::Ignored => {
                    if dispatch_global_key(ks, window, cx) {
                        cx.stop_propagation();
                    }
                    return;
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let rows = self.rows(cx);
        let source = self.effects.read(cx).controller().source();
        let current = rows.iter().position(|r| Some(r.line) == source);
        match ks.key.as_str() {
            "up" => {
                if let Some(i) = current.filter(|i| *i > 0) {
                    self.pick(i - 1, ks.modifiers, cx);
                }
            }
            "down" => {
                let next = current.map_or(0, |i| i + 1);
                if next < rows.len() {
                    self.pick(next, ks.modifiers, cx);
                }
            }
            "space" => self.tick_current(cx),
            _ => {
                if !dispatch_global_key(ks, window, cx) {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pick_style(&mut self, id: &str, cx: &mut Context<Self>) {
        let styles = Self::styles(&self.all_rows(cx));
        self.style_filter = match id.parse::<usize>() {
            Ok(0) | Err(_) => String::new(),
            Ok(i) => styles.get(i - 1).cloned().unwrap_or_default(),
        };
        cx.notify();
    }

    fn render_header(&self, pal: &Pal, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = self.effects.read(cx).controller();
        let preview_on = c.preview_on_video();
        let can_loop = self.line_loop.has_video(cx) && c.source().is_some();
        let looping = self.line_loop.is_looping(cx);
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(
                tool_button(
                    "node-preview-on-video",
                    "show",
                    None,
                    true,
                    preview_on,
                    pal,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.effects.update(cx, |e, cx| {
                        e.controller_mut(cx).set_preview_on_video(!preview_on);
                        e.request(NodeEffectsEvent::Changed, cx);
                    });
                })),
            )
            .child(
                tool_button(
                    "node-loop",
                    "loop",
                    None,
                    can_loop,
                    looping,
                    pal,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if !can_loop {
                        return;
                    }
                    if looping {
                        this.line_loop.stop(cx);
                    } else {
                        this.loop_source(cx);
                    }
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    fn preview_rows(&self, range: Range<usize>, cx: &App) -> Vec<impl IntoElement + use<>> {
        let pal = &Pal::of(cx);
        let lines = self.effects.read(cx).controller().preview_lines();
        let shown = lines.get(range.clone()).unwrap_or_default();
        range
            .zip(shown)
            .map(|(i, l)| {
                div()
                    .id(("node-preview-line", i))
                    .w_full()
                    .flex_shrink_0()
                    .h(UiFont::label_height(cx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .ml(px(6.0))
                            .w(px(20.0))
                            .text_right()
                            .text_color(pal.muted)
                            .child(SharedString::from(l.layer.value.to_string())),
                    )
                    .child(
                        div()
                            .mono_font(cx)
                            .text_color(pal.muted)
                            .child(SharedString::from(line_time(
                                l.start.value.microseconds() / 1000,
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .mr(px(6.0))
                            .mono_font(cx)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(
                                String::from_utf8_lossy(&l.text).into_owned(),
                            )),
                    )
            })
            .collect()
    }

    fn source_row(
        &self,
        i: usize,
        r: &SourceLineRow,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pal = &Pal::of(cx);
        let c = self.effects.read(cx).controller();
        let (source, editable) = (c.source(), c.editable());
        let current = Some(r.line) == source;
        let raised = pal.raised;
        let line = r.line;
        let chosen = r.chosen;
        let mut row = div()
            .id(("node-source", i))
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(px(28.0))
            .px(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .when(current, |d| d.bg(pal.select))
            .when(!current && r.selected, |d| d.bg(alpha(pal.select, 0.5)))
            .when(!current && !r.selected, move |d| {
                d.hover(move |s| s.bg(raised))
            });
        if current {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(3.0))
                    .h_full()
                    .bg(pal.accent),
            );
        }
        row.child(
            div()
                .id(("node-source-tick", i))
                .size(px(16.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border_1()
                .border_color(if !editable {
                    pal.disabled
                } else if chosen {
                    pal.accent
                } else {
                    pal.control
                })
                .bg(if chosen && editable {
                    pal.accent
                } else {
                    pal.field
                })
                .when(chosen, |d| {
                    d.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(if editable {
                                pal.on_accent
                            } else {
                                pal.disabled
                            })
                            .child("✓"),
                    )
                })
                .when(editable, |d| {
                    d.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.effects.update(cx, |e, cx| {
                                e.with_document(cx, |c, s| c.set_chosen(&[line], !chosen, s));
                            });
                        }),
                    )
                }),
        )
        .child(
            div()
                .w(px(28.0))
                .flex_shrink_0()
                .text_right()
                .mono_font(cx)
                .text_color(pal.muted)
                .child(SharedString::from(r.number.to_string())),
        )
        .child(
            div()
                .flex_shrink_0()
                .mono_font(cx)
                .text_color(pal.muted)
                .child(SharedString::from(line_time(r.start_ms))),
        )
        .child(
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .text_color(pal.muted)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(r.style.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(r.text.clone())),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.filter_focused = false;
                this.pick(i, ev.modifiers, cx);
                cx.notify();
            }),
        )
    }

    #[allow(clippy::too_many_lines)]
    fn render_body(
        &mut self,
        pal: &Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let e = self.effects.read(cx);
        let c = e.controller();
        if !c.has_graph() {
            return div()
                .size_full()
                .p(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .text_center()
                .text_color(pal.muted)
                .child(SharedString::from(tr(
                    cx,
                    "node-effects-pick-or-add-a-graph",
                )))
                .into_any_element();
        }
        let source_number = e.document(cx).map_or(0, |d| c.source_number(d));
        let has_source = c.source().is_some();
        let trusted = c.trusted();
        let kept = c.preview_kept();
        let preview_count = c.preview_lines().len();
        let preview_ms = c.preview_ms();
        let resolution = c.preview_resolution().filter(|r| r.width > 0);
        let typesetting = c.typesetting();
        let has_lua = c.has_lua();
        let has_problems = !c.problems().is_empty();
        let editable = c.editable();
        let chosen_count = c.chosen_count();
        let not_found = c.chosen_not_found();
        let can_grid = c.can_use_grid_selection();
        let all_styles = c.all_styles();
        let style = c.style();
        let all_rows = self.all_rows(cx);
        let styles = Self::styles(&all_rows);
        let rows = self.rows(cx);

        let line_count = |n: usize| {
            if n == 1 {
                tr(cx, "node-effects-1-line")
            } else {
                tr_count(cx, "node-effects-lines", n, &[])
            }
        };
        let title = if !has_source || !trusted {
            tr(cx, "node-effects-preview")
        } else {
            tr_args(
                cx,
                "node-effects-preview-on-line",
                &[&source_number.to_string()],
            )
        };
        let mut head = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(title)),
            );
        if let Some(r) = resolution {
            let accent = pal.accent;
            head = head.child(
                div()
                    .id("node-set-script-resolution")
                    .p(px(2.0))
                    .text_color(accent)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(SharedString::from(tr_args(
                        cx,
                        "node-effects-set-to",
                        &[&r.width.to_string(), &r.height.to_string()],
                    )))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.edit(cx, |c, s| c.set_script_resolution(s));
                        });
                    })),
            );
        }
        head = head.child(div().flex_1());
        if kept {
            head = head.child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.warning)
                    .child(SharedString::from(tr(
                        cx,
                        "node-effects-kept-from-the-last-run",
                    ))),
            );
        } else if preview_count > 0 {
            let ms = if preview_ms < 10.0 {
                format!("{preview_ms:.1}")
            } else {
                format!("{}", preview_ms.round())
            };
            head = head.child(
                div()
                    .text_color(pal.muted)
                    .child(SharedString::from(format!(
                        "{} · {}",
                        line_count(preview_count),
                        tr_args(cx, "node-effects-ms-128e54c8", &[&ms])
                    ))),
            );
        }
        let mut preview = div()
            .w_full()
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(head);
        if preview_count == 0 {
            let text = if !has_source && typesetting {
                tr(cx, "node-effects-no-lines-to-preview-on")
            } else if !has_source {
                tr(cx, "node-effects-no-karaoke-line-of-this")
            } else if has_lua && !trusted {
                tr(cx, "node-effects-nothing-runs-until-you-trust")
            } else if has_problems {
                tr(cx, "node-effects-no-preview-the-graph-has")
            } else {
                tr_args(
                    cx,
                    "node-effects-the-graph-writes-no-lines",
                    &[&source_number.to_string()],
                )
            };
            preview = preview.child(
                div()
                    .w_full()
                    .text_color(pal.muted)
                    .child(SharedString::from(text)),
            );
        } else {
            let list = uniform_list(
                "node-preview-lines",
                preview_count,
                cx.processor(|this, range: Range<usize>, _, cx| this.preview_rows(range, cx)),
            )
            .track_scroll(&self.preview_scroll);
            let row = f32::from(UiFont::label_height(cx));
            let height = |rows: usize| (rows as f32 * row).min(120.0) + 2.0;
            let least = px(height(preview_count.min(2)));
            preview = preview.min_h(least + px(row + 26.0)).child(
                div()
                    .w_full()
                    .h(px(height(preview_count)))
                    .min_h(least)
                    .p(px(1.0))
                    .bg(pal.field)
                    .border_1()
                    .border_color(pal.line)
                    .when(kept, |d| d.opacity(0.6))
                    .child(list.size_full()),
            );
        }

        let summary = if typesetting {
            tr_count(cx, "node-effects-chosen-line-s", chosen_count, &[])
        } else {
            let lines = if all_rows.len() == 1 {
                tr(cx, "node-effects-1-karaoke-line")
            } else {
                tr_count(cx, "node-effects-karaoke-lines", all_rows.len(), &[])
            };
            format!(
                "{lines}, {}",
                if all_styles {
                    tr(cx, "node-effects-all-styles-3d46a9d8")
                } else {
                    style
                }
            )
        };
        let mut sources_head = div()
            .w_full()
            .px(px(10.0))
            .pt(px(10.0))
            .pb(px(4.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(SharedString::from(tr(cx, "node-effects-source-lines"))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(pal.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(summary)),
                    ),
            );
        if not_found > 0 {
            sources_head = sources_head.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(6.0))
                    .child(div().mt(px(1.0)).child(icon(
                        "notice-warning",
                        14.0,
                        pal.warning,
                        pal.warning,
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .flex_1()
                            .text_color(pal.warning)
                            .child(SharedString::from(tr_count(
                                cx,
                                "node-effects-chosen-line-s-weren-t",
                                not_found,
                                &[],
                            ))),
                    ),
            );
        }
        let mut filters = div().w_full().flex().flex_row().items_center().gap(px(6.0));
        if styles.len() > 1 {
            let shown = if self.style_filter.is_empty() {
                tr(cx, "node-effects-all-styles-47cacef4")
            } else {
                self.style_filter.clone()
            };
            let mut items = vec![tr(cx, "node-effects-all-styles-47cacef4")];
            items.extend(styles.iter().cloned());
            let current = if self.style_filter.is_empty() {
                0
            } else {
                styles
                    .iter()
                    .position(|s| *s == self.style_filter)
                    .map_or(0, |i| i + 1)
            };
            let style_box = self.style_box.clone();
            filters = filters.child(
                div()
                    .relative()
                    .child(bounds_probe(self.style_box.clone()))
                    .child(
                        combo(
                            "node-source-style",
                            shown,
                            120.0,
                            true,
                            self.menu.is_some(),
                            pal,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.menu = Some(Menu::combo_list(
                                    "source-style",
                                    items.iter().cloned(),
                                    style_box.get(),
                                    Some(current),
                                ));
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        filters = filters
            .child(
                div().flex_1().min_w_0().child(
                    text_field(
                        "node-source-filter",
                        &self.filter,
                        self.filter_focused,
                        &tr(cx, "node-effects-text-actor-or-time"),
                        pal,
                    )
                    .w_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.filter_focused = true;
                            window.focus(&this.focus, cx);
                            cx.notify();
                        }),
                    ),
                ),
            )
            .child(segmented(
                &[tr(cx, "node-effects-all"), tr(cx, "node-effects-chosen")],
                usize::from(self.chosen_only),
                pal,
                cx,
            ));
        sources_head = sources_head.child(filters);
        let choose_all = if self.style_filter.is_empty() {
            tr(cx, "node-effects-choose-all-766aaa84")
        } else {
            tr_args(
                cx,
                "node-effects-choose-all-8a2a5b8c",
                &[&self.style_filter],
            )
        };
        sources_head = sources_head.child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(4.0))
                .ml(px(-12.0))
                .child(
                    button(
                        "node-source-choose-all",
                        choose_all,
                        false,
                        true,
                        editable && chosen_count < all_rows.len(),
                        pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let style = this.style_filter.clone();
                        this.effects.update(cx, |e, cx| {
                            e.with_document(cx, |c, s| c.choose_style(&style, s));
                        });
                    })),
                )
                .child(
                    button(
                        "node-source-clear",
                        tr(cx, "node-effects-clear"),
                        false,
                        true,
                        editable && chosen_count > 0,
                        pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.with_document(cx, |c, s| c.clear_chosen(s));
                        });
                    })),
                )
                .child(
                    button(
                        "node-source-use-grid",
                        tr(cx, "node-effects-use-the-grid-s-selection"),
                        false,
                        true,
                        editable && can_grid,
                        pal,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.effects.update(cx, |e, cx| {
                            e.with_document(cx, |c, s| c.use_grid_selection(s));
                        });
                    })),
                ),
        );

        let least_height = px(rows.len().min(3) as f32 * 28.0);
        let list = div()
            .id("node-source-list")
            .w_full()
            .flex_1()
            .min_h(least_height)
            .child(
                uniform_list(
                    "node-source-rows",
                    rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|i| Some(this.source_row(i, rows.get(i)?, cx)))
                            .collect()
                    }),
                )
                .size_full()
                .track_scroll(&self.list_scroll),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(preview)
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(pal.line))
            .child(sources_head)
            .child(list)
            .into_any_element()
    }
}

fn segmented(
    choices: &[String],
    current: usize,
    pal: &Pal,
    cx: &mut Context<NodeSourcesView>,
) -> AnyElement {
    let n = choices.len();
    let mut group = div()
        .h(px(CONTROL_HEIGHT))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .rounded(px(RADIUS))
        .border_px(px(1.0))
        .border_color(pal.control);
    for (i, t) in choices.iter().enumerate() {
        let checked = current == i;
        let raised = pal.raised;
        group = group.child(
            div()
                .id(("node-source-shown", i))
                .h_full()
                .px(px(10.0))
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .when(i > 0, |d| d.border_l_1().border_color(pal.control))
                .when(i == 0, |d| d.rounded_l(px(RADIUS - 1.0)))
                .when(i + 1 == n, |d| d.rounded_r(px(RADIUS - 1.0)))
                .when(checked, |d| d.bg(pal.select))
                .when(!checked, move |d| {
                    d.hover(move |s| s.bg(alpha(raised, 0.6))).cursor_pointer()
                })
                .child(SharedString::from(t.clone()))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.chosen_only = i == 1;
                    cx.notify();
                })),
        );
    }
    group.into_any_element()
}

impl Focusable for NodeSourcesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Panel for NodeSourcesView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(tr(cx, "node-effects-source-lines"))
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let pal = Pal::of(cx);
        Some(self.render_header(&pal, window, cx))
    }
}

impl BasePanel for NodeSourcesView {
    fn panel_name(&self) -> &'static str {
        PANEL_NODE_SOURCES
    }
}

impl Render for NodeSourcesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = Pal::of(cx);
        let body = self.render_body(&pal, window, cx);
        let mut root = div()
            .id("node-sources")
            .size_full()
            .bg(pal.panel)
            .text_color(pal.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if this.filter_focused {
                        this.filter_focused = false;
                        cx.notify();
                    }
                }),
            )
            .child(body);
        if let Some(m) = &self.menu {
            root = root.child(menu_popup(
                m,
                &pal,
                window,
                cx,
                |v: &mut Self| &mut v.menu,
                |this, id, _, cx| {
                    this.pick_style(id, cx);
                },
            ));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, WindowHandle};
    use hikari_ass::load_ass;
    use hikari_document::{DraftChange, SubtitleDocument};
    use hikari_shell::{
        MediaSessionEntity, MediaSessionHandle, VideoRequest, WorkspaceEntity, media_session_in,
        register_shell_window,
    };
    use hikari_subtitle::DocumentTime;

    use super::*;

    #[gpui::test]
    fn a_loop_follows_only_the_line_of_its_own_window(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let effects = cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            cx.set_global(WorkspaceHandle(workspace.clone()));
            NodeEffects::global(cx)
        });
        let activate = |shell, cx: &mut TestAppContext| {
            workspace.update(cx, |w, cx| w.activate_window(shell, cx));
            cx.run_until_parked();
        };
        let [(_, first), (panel, second)] = [0, 1].map(|_| {
            let panel: WindowHandle<NodeSourcesView> = cx.add_window(|window, cx| {
                register_shell_window(window, cx);
                NodeSourcesView::new(window, cx)
            });
            let shell = panel.read_with(cx, |view, _| view.shell).expect("open");
            let song = load_ass(
                b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                  Dialogue: 0,0:00:01.00,0:00:09.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
            );
            let document = SubtitleDocument::new(song.document);
            workspace.update(cx, |w, cx| w.create_unsaved_in(shell, document, cx));
            activate(shell, cx);
            let added = effects.update(cx, |e, cx| e.edit(cx, |c, doc| c.new_graph(doc)));
            assert_eq!(added, Some(true));
            (panel, shell)
        });
        let move_start_to = |start_ms: i64, cx: &mut TestAppContext| {
            let change = DraftChange {
                start: Some(DocumentTime::from_microseconds(start_ms * 1_000)),
                ..DraftChange::default()
            };
            let moved = effects.update(cx, |e, cx| {
                let line = e.controller().source().expect("a source line");
                e.edit(cx, |_, doc| {
                    doc.edit_draft(line, &change) && doc.commit_draft()
                })
            });
            assert_eq!(moved, Some(true));
            cx.run_until_parked();
        };
        let media = cx.update(|cx| media_session_in(second, cx)).expect("open");
        let asked: Rc<RefCell<Vec<VideoRequest>>> = Rc::default();
        let seen = Rc::clone(&asked);
        let _sub = cx.update(|cx| {
            cx.subscribe(&media, move |_, request: &VideoRequest, _| {
                seen.borrow_mut().push(*request);
            })
        });
        let loop_from = |start_ms| VideoRequest::LoopSpan {
            start_ms,
            end_ms: 9_000,
        };

        panel
            .update(cx, |view, _, cx| view.loop_source(cx))
            .expect("open");
        media.update(cx, |media, cx| media.set_video_loops(true, cx));
        move_start_to(3_000, cx);
        assert_eq!(asked.take(), [loop_from(1_000), loop_from(3_000)]);

        activate(first, cx);
        move_start_to(4_000, cx);
        assert_eq!(asked.take(), []);
    }
}
