use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, accesskit, div, prelude::*, px, uniform_list,
};
use gpui_component::input::InputEvent;
use hikari_dock::{BasePanel, Panel, PanelEvent};
use hikari_shell::controls::{
    CheckBox, ComboBox, ScrollBar, Segment, SegmentedButtons, TextField, control_scope, scroll_area,
};
use hikari_shell::{
    EmptyStateView, HeaderTool, HeaderTools, LineLoop, LocaleDirectionExt as _,
    active_shell_window, header_row, panel_padding_px, shell_window_of,
};
use hikari_subtitle::LineId;
use hikari_theme::ui_font::{UiFont, UiFontStyled as _};

use crate::controller::SourceLineRow;
use crate::field_inputs::{FieldInputs, FieldText};
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{dispatch_global_key, tr, tr_args, tr_count};
use crate::widgets::{Pal, alpha, button, icon, tnum};

const ROW_HEIGHT: f32 = 32.0;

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

#[derive(Default, PartialEq)]
struct RowFilter {
    text: String,
    style: String,
    chosen_only: bool,
}

impl RowFilter {
    fn takes(&self, row: &SourceLineRow) -> bool {
        (self.style.is_empty() || row.style == self.style)
            && (!self.chosen_only || row.chosen)
            && (self.text.is_empty()
                || row.text.to_lowercase().contains(&self.text)
                || row.actor.to_lowercase().contains(&self.text)
                || line_time(row.start_ms).contains(&self.text))
    }
}

struct SourceRows {
    filter: RowFilter,
    all: Rc<[SourceLineRow]>,
    styles: Rc<[String]>,
    shown: Rc<[SourceLineRow]>,
}

fn styles_of(rows: &[SourceLineRow]) -> Rc<[String]> {
    let mut seen = HashSet::new();
    rows.iter()
        .filter(|row| seen.insert(row.style.as_str()))
        .map(|row| row.style.clone())
        .collect()
}

/// The Source lines panel: the run's preview lines and the karaoke lines a graph applies to
/// (`NodeSourceLines.qml`).
pub struct NodeSourcesView {
    effects: Entity<NodeEffects>,
    focus: FocusHandle,
    header: HeaderTools,
    filter: String,
    fields: FieldInputs<()>,
    style_filter: String,
    chosen_only: bool,
    anchor: Option<(Option<EntityId>, LineId)>,
    rows: RefCell<Option<Rc<SourceRows>>>,
    line_loop: LineLoop,
    list_scroll: UniformListScrollHandle,
    preview_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for NodeSourcesView {}

impl NodeSourcesView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let effects = NodeEffects::of(window, cx);
        let shell = shell_window_of(window.window_handle().window_id(), cx)
            .unwrap_or_else(|| active_shell_window(cx));
        let line_loop = LineLoop::new(shell);
        let mut subscriptions =
            vec![
                cx.subscribe(&effects, |this, _, event: &NodeEffectsEvent, cx| {
                    if *event == NodeEffectsEvent::Changed {
                        this.rows.take();
                        this.follow_loop(cx);
                        cx.notify();
                    }
                }),
            ];
        subscriptions.push(cx.observe(&effects, |this, _, _| {
            this.rows.take();
        }));
        subscriptions.extend(line_loop.redraw_on_change(cx));
        Self {
            effects,
            focus: cx.focus_handle(),
            header: HeaderTools::default(),
            filter: String::new(),
            fields: FieldInputs::default(),
            style_filter: String::new(),
            chosen_only: false,
            anchor: None,
            rows: RefCell::default(),
            line_loop,
            list_scroll: UniformListScrollHandle::new(),
            preview_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn rows(&self, cx: &App) -> Rc<SourceRows> {
        let filter = RowFilter {
            text: self.filter.trim().to_lowercase(),
            style: self.style_filter.clone(),
            chosen_only: self.chosen_only,
        };
        let mut known = self.rows.borrow_mut();
        if let Some(rows) = known.as_ref().filter(|rows| rows.filter == filter) {
            return Rc::clone(rows);
        }
        let (all, styles) = match known.as_ref() {
            Some(rows) => (Rc::clone(&rows.all), Rc::clone(&rows.styles)),
            None => {
                let e = self.effects.read(cx);
                let all: Rc<[SourceLineRow]> = e
                    .document(cx)
                    .map(|document| e.controller().sources(document))
                    .unwrap_or_default()
                    .into();
                let styles = styles_of(&all);
                (all, styles)
            }
        };
        let shown = if filter == RowFilter::default() {
            Rc::clone(&all)
        } else {
            all.iter()
                .filter(|row| filter.takes(row))
                .cloned()
                .collect()
        };
        let rows = Rc::new(SourceRows {
            filter,
            all,
            styles,
            shown,
        });
        *known = Some(Rc::clone(&rows));
        rows
    }

    fn pick(&mut self, row: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let rows = Rc::clone(&self.rows(cx).shown);
        let Some(id) = rows.get(row).map(|r| r.line) else {
            return;
        };
        let session = self
            .effects
            .read(cx)
            .session_entity()
            .map(Entity::entity_id);
        let anchor_row = self
            .anchor
            .filter(|(anchor_session, _)| modifiers.shift && *anchor_session == session)
            .and_then(|(_, line)| rows.iter().position(|r| r.line == line));
        let selection: Vec<LineId> = if let Some(anchor_row) = anchor_row {
            rows[anchor_row.min(row)..=anchor_row.max(row)]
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
            self.anchor = Some((session, id));
            chosen
        } else {
            self.anchor = Some((session, id));
            vec![id]
        };
        self.effects.update(cx, |e, cx| {
            e.with_document(cx, |c, _| {
                c.set_source_selection(&selection);
                c.set_source(id);
            });
        });
        self.list_scroll
            .scroll_to_item(row, ScrollStrategy::Nearest);
    }

    fn tick_current(&mut self, cx: &mut Context<Self>) {
        let source = self.effects.read(cx).controller().source();
        let picked: Vec<SourceLineRow> = self
            .rows(cx)
            .shown
            .iter()
            .filter(|r| r.selected || Some(r.line) == source)
            .cloned()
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

    fn follow_loop(&mut self, cx: &mut Context<Self>) {
        let span = self.source_span(cx);
        self.line_loop.follow(span, cx);
    }

    fn key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.fields.typing(window, cx) {
            if dispatch_global_key(ks, true, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if matches!(ks.key.as_str(), "up" | "down" | "space") && !self.focus.is_focused(window) {
            return;
        }
        let rows = Rc::clone(&self.rows(cx).shown);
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
                if !dispatch_global_key(ks, false, window, cx) {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn filter_event(&mut self, _: &(), event: &InputEvent, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) {
            self.filter = self.fields.text(&(), cx).unwrap_or_default();
            cx.notify();
        }
    }

    fn pick_style(&mut self, index: usize, cx: &mut Context<Self>) {
        let styles = Rc::clone(&self.rows(cx).styles);
        self.style_filter = index
            .checked_sub(1)
            .and_then(|i| styles.get(i).cloned())
            .unwrap_or_default();
        cx.notify();
    }

    fn header_tools(&self, cx: &mut Context<Self>) -> [HeaderTool; 2] {
        let c = self.effects.read(cx).controller();
        let preview_on = c.preview_on_video();
        let can_loop = self.line_loop.has_video(cx) && c.source().is_some();
        let looping = self.line_loop.is_looping(cx);
        let effects = self.effects.downgrade();
        let view = cx.weak_entity();
        [
            HeaderTool::new(
                "node-preview-on-video",
                tr(cx, "node-effects-preview-on-the-video"),
                move |_, cx| {
                    let _ = effects.update(cx, |e, cx| {
                        e.controller_mut(cx).set_preview_on_video(!preview_on);
                        e.request(NodeEffectsEvent::Changed, cx);
                    });
                },
            )
            .icon("show")
            .checked(preview_on),
            HeaderTool::new(
                "node-loop",
                tr(cx, "node-effects-loop-the-line"),
                move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if looping {
                            this.line_loop.stop(cx);
                        } else {
                            this.loop_source(cx);
                        }
                        cx.notify();
                    });
                },
            )
            .icon("loop")
            .checked(looping)
            .enabled(can_loop),
        ]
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
                    .flex_row_for(pal.dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .ms_for(pal.dir, px(6.0))
                            .w(px(20.0))
                            .text_align_for(pal.dir.flipped())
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
                            .ms_for(pal.dir.flipped(), px(6.0))
                            .text_align_by(&String::from_utf8_lossy(&l.text))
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
        let tick = cx.listener(move |this, on: &bool, _, cx| {
            this.effects.update(cx, |e, cx| {
                e.with_document(cx, |c, s| c.set_chosen(&[line], *on, s));
            });
        });
        let mut row = div()
            .id(("node-source", i))
            .role(accesskit::Role::ListItem)
            .aria_label(tr_args(
                cx,
                "node-effects-line-e77fc286",
                &[&r.number.to_string(), &r.text],
            ))
            .aria_selected(r.selected)
            .aria_toggled(chosen.into())
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(px(ROW_HEIGHT))
            .px(panel_padding_px())
            .flex()
            .flex_row_for(pal.dir)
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
                    .when(!pal.dir.is_rtl(), |d| d.left_0())
                    .when(pal.dir.is_rtl(), |d| d.right_0())
                    .top_0()
                    .w(px(3.0))
                    .h_full()
                    .bg(pal.accent),
            );
        }
        row.child(
            div()
                .flex_shrink_0()
                .child(
                    CheckBox::new(("node-source-tick", i), "")
                        .aria_label(tr_args(
                            cx,
                            "node-effects-line-1024d166",
                            &[&r.number.to_string()],
                        ))
                        .checked(chosen)
                        .disabled(!editable)
                        .no_focus()
                        .on_toggle(move |on, window, cx| tick(&on, window, cx)),
                )
                .when(editable, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                }),
        )
        .child(
            div()
                .w(px(28.0))
                .flex_shrink_0()
                .text_align_for(pal.dir.flipped())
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
                .text_align_by(&r.style)
                .child(SharedString::from(r.style.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_align_by(&r.text)
                .child(SharedString::from(r.text.clone())),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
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
            let empty = EmptyStateView::new(tr(cx, "node-effects-pick-or-add-a-graph"))
                .with_icon("node-editor");
            return div().size_full().child(empty).into_any_element();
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
        let awaited = c.preview_awaited();
        let editable = c.editable();
        let chosen_count = c.chosen_count();
        let left_out = [
            ("node-effects-chosen-line-s-weren-t", c.chosen_not_found()),
            ("node-effects-chosen-lines-with-an-effect", c.chosen_taken()),
        ];
        let can_grid = c.can_use_grid_selection();
        let all_styles = c.all_styles();
        let style = c.style();
        let listed = self.rows(cx);
        let (all_rows, styles) = (&listed.all, &listed.styles);
        let rows = Rc::clone(&listed.shown);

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
            .flex_row_for(pal.dir)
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
            head = head.child(div().font_features(tnum()).text_color(pal.muted).child(
                SharedString::from(format!(
                    "{} · {}",
                    line_count(preview_count),
                    tr_args(cx, "node-effects-ms-128e54c8", &[&ms])
                )),
            ));
        }
        let mut preview = div()
            .w_full()
            .p(panel_padding_px())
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
            } else if awaited {
                String::new()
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
            let preview_handle = self.preview_scroll.0.borrow().base_handle.clone();
            preview = preview.min_h(least + px(row + 26.0)).child(scroll_area(
                div()
                    .w_full()
                    .h(px(height(preview_count)))
                    .min_h(least)
                    .bg(pal.field)
                    .border_1()
                    .border_color(pal.line)
                    .when(kept, |d| d.opacity(0.6)),
                list.size_full(),
                ScrollBar::vertical("node-preview-scroll-bar", &preview_handle),
            ));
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
            .px(panel_padding_px())
            .pt(panel_padding_px())
            .pb(px(4.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(pal.dir)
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
                            .font_features(tnum())
                            .text_color(pal.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(summary)),
                    ),
            );
        for (text, count) in left_out.into_iter().filter(|(_, count)| *count > 0) {
            sources_head = sources_head.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(pal.dir)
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
                            .child(SharedString::from(tr_count(cx, text, count, &[]))),
                    ),
            );
        }
        let filter_text = tr(cx, "node-effects-text-actor-or-time");
        let filter = self.fields.line(
            &(),
            FieldText {
                text: self.filter.clone(),
                placeholder: filter_text.clone(),
                scrub: None,
            },
            Self::filter_event,
            window,
            cx,
        );
        let mut filters = div()
            .w_full()
            .flex()
            .flex_row_for(pal.dir)
            .items_center()
            .gap(px(6.0));
        if styles.len() > 1 {
            let shown = if self.style_filter.is_empty() {
                tr(cx, "node-effects-all-styles-47cacef4")
            } else {
                self.style_filter.clone()
            };
            let mut items = vec![tr(cx, "node-effects-all-styles-47cacef4").into()];
            items.extend(styles.iter().cloned().map(SharedString::from));
            let current = styles
                .iter()
                .position(|s| *s == self.style_filter)
                .map_or(0, |i| i + 1);
            let pick = cx.listener(|this, i: &usize, _, cx| this.pick_style(*i, cx));
            filters = filters.child(
                div().w(px(120.0)).flex_shrink_0().child(
                    ComboBox::new("node-source-style", items, Some(current))
                        .display_text(shown)
                        .aria_label(tr(cx, "node-effects-style"))
                        .on_select(move |i, window, cx| pick(&i, window, cx)),
                ),
            );
        }
        let show = cx.listener(|this, i: &usize, _, cx| {
            this.chosen_only = *i == 1;
            cx.notify();
        });
        filters = filters
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new("node-source-filter", &filter).aria_label(filter_text)),
            )
            .child(
                div().flex_shrink_0().child(
                    SegmentedButtons::new(
                        "node-source-shown",
                        vec![
                            Segment::new(tr(cx, "node-effects-all")),
                            Segment::new(tr(cx, "node-effects-chosen")),
                        ],
                        usize::from(self.chosen_only),
                    )
                    .aria_label(tr(cx, "node-effects-show"))
                    .on_activate(move |i, window, cx| show(&i, window, cx)),
                ),
            );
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
                .flex_row_for(pal.dir)
                .flex_wrap()
                .gap(px(4.0))
                .ms_for(pal.dir, px(-12.0))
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

        let least_height = px(rows.len().min(3) as f32 * ROW_HEIGHT);
        let list_handle = self.list_scroll.0.borrow().base_handle.clone();
        let list = div()
            .id("node-source-list")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "node-effects-source-lines"))
            .relative()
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
            )
            .child(ScrollBar::vertical("node-source-scroll-bar", &list_handle).at_edge());

        div()
            .size_full()
            .flex()
            .flex_col()
            .text_align_for(pal.dir)
            .child(preview)
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(pal.line))
            .child(sources_head)
            .child(list)
            .into_any_element()
    }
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
        let tools = self.header_tools(cx);
        let row = header_row(cx).children(tools.iter().map(HeaderTool::button));
        self.header
            .fit(PANEL_NODE_SOURCES, tools.into(), row, window, cx)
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
        self.fields.drop_undrawn(&self.focus, window, cx);
        control_scope(div())
            .id("node-sources")
            .size_full()
            .bg(pal.panel)
            .text_color(pal.text)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, WindowHandle};
    use hikari_ass::load_ass;
    use hikari_document::{DraftChange, SubtitleDocument};
    use hikari_settings::WindowId;
    use hikari_shell::{
        MediaSessionEntity, MediaSessionHandle, VideoRequest, WorkspaceEntity, WorkspaceHandle,
        media_session_in, register_shell_window,
    };
    use hikari_subtitle::DocumentTime;

    use super::*;

    #[gpui::test]
    fn a_loop_follows_only_the_line_of_its_own_window(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            gpui_component::init(cx);
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            cx.set_global(WorkspaceHandle(workspace.clone()));
        });
        let activate = |shell, cx: &mut TestAppContext| {
            workspace.update(cx, |w, cx| w.activate_window(shell, cx));
            cx.run_until_parked();
        };
        let [(first_panel, first), (panel, second)] = [0, 1].map(|_| {
            let mut shell = WindowId(0);
            let panel: WindowHandle<NodeSourcesView> = cx.add_window(|window, cx| {
                shell = register_shell_window(window, cx);
                NodeSourcesView::new(window, cx)
            });
            let effects = panel
                .read_with(cx, |view, _| view.effects.clone())
                .expect("open");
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
        let move_start_to =
            |panel: WindowHandle<NodeSourcesView>, start_ms: i64, cx: &mut TestAppContext| {
                let effects = panel
                    .read_with(cx, |view, _| view.effects.clone())
                    .expect("open");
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
        move_start_to(panel, 3_000, cx);
        assert_eq!(asked.take(), [loop_from(1_000), loop_from(3_000)]);

        activate(first, cx);
        move_start_to(first_panel, 4_000, cx);
        assert_eq!(asked.take(), []);
    }

    #[gpui::test]
    fn a_shift_range_starts_from_the_picked_line_after_the_filter_changes(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            gpui_component::init(cx);
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            cx.set_global(WorkspaceHandle(workspace.clone()));
        });
        let mut shell = WindowId(0);
        let panel = cx.add_window(|window, cx| {
            shell = register_shell_window(window, cx);
            NodeSourcesView::new(window, cx)
        });
        let song = load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}one\n\
              Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\k50}song two\n\
              Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k50}song three\n\
              Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\k50}song four\n",
        );
        workspace.update(cx, |w, cx| {
            w.create_unsaved_in(shell, SubtitleDocument::new(song.document), cx);
            w.activate_window(shell, cx);
        });
        cx.run_until_parked();

        let selected = panel
            .update(cx, |view, _, cx| {
                let added = view
                    .effects
                    .update(cx, |e, cx| e.edit(cx, |c, doc| c.new_graph(doc)));
                assert_eq!(added, Some(true));
                view.rows.take();
                view.pick(1, Modifiers::default(), cx);
                view.filter = "song".to_owned();
                view.pick(2, Modifiers::shift(), cx);
                view.rows.take();
                let rows = view.rows(cx);
                rows.all
                    .iter()
                    .filter(|r| r.selected)
                    .map(|r| r.text.clone())
                    .collect::<Vec<_>>()
            })
            .expect("open");
        assert_eq!(selected, ["song two", "song three", "song four"]);
    }
}
