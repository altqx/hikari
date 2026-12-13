use std::borrow::Cow;
use std::collections::BTreeSet;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, MouseDownEvent, Render, Rgba, SharedString, Window, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_document::DocumentSession;
use hikari_i18n::I18n;
use hikari_shell::{
    EmptyStateView, HotkeyWindow, I18nEntity, Keymap, PanelDescriptor, PanelRegistration,
    VideoOverlayRegistry, active_theme, colour_to_rgba, display_shortcut, hotkey_name,
    panel_padding_px,
};
use hikari_theme::{Roles, ThemeMetrics};
use serde_json::Value;

use crate::add_popup::AddPopupRowKind;
use crate::canvas::{
    MINIMAP_HEIGHT, MINIMAP_WIDTH, NodeCanvasState, TRUST_BAR_HEIGHT, card_height, card_width,
};
use crate::catalogue_text::format_inline_code;
use crate::controller::{FormChoiceItem, NodeEffectsController};
use crate::inspector_layout::{
    ChoiceDropdownKeyOutcome, ChoiceDropdownRowKind, ChoiceDropdownState, FieldControlKind,
    GraphRenameBoxState, compute_inspector_layout_i18n, mode_bar_problems_pill_i18n,
};
use crate::with_bundled_i18n;

pub const PANEL_NODE_EFFECTS: &str = "NodeEffects";

fn with_i18n<R>(i18n: &Option<Entity<I18nEntity>>, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match i18n {
        Some(entity) => f(entity.read(cx).runtime()),
        None => with_bundled_i18n(f),
    }
}

fn tr(i18n: &Option<Entity<I18nEntity>>, cx: &App, key: &str) -> SharedString {
    with_i18n(i18n, cx, |r| SharedString::from(r.get(key).into_owned()))
}

fn with_alpha(colour: Rgba, alpha: f32) -> Rgba {
    Rgba {
        r: colour.r,
        g: colour.g,
        b: colour.b,
        a: alpha,
    }
}

/// GPUI Node effects mode panel combining Mode Bar, Canvas, Inspector Form, Add Popup, and Source Lines.
pub struct NodePanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: NodeEffectsController,
    canvas: NodeCanvasState,
    choice_dropdown: ChoiceDropdownState,
    graph_rename: GraphRenameBoxState,
    quick_open_opened: bool,
    problems_popup_open: bool,
    session: Option<DocumentSession>,
    inspector_width: f32,
    focus_handle: FocusHandle,
}

impl EventEmitter<PanelEvent> for NodePanelView {}

impl NodePanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "node-effects-node-effects");
        let cached_i18n_gen = i18n.as_ref().map_or(0, |e| e.read(cx).generation());
        let mut controller = NodeEffectsController::new();
        controller.set_editable(true);
        controller.set_i18n(I18n::bundled());
        Self {
            title,
            cached_i18n_gen,
            i18n,
            controller,
            canvas: NodeCanvasState::default(),
            choice_dropdown: ChoiceDropdownState::default(),
            graph_rename: GraphRenameBoxState::default(),
            quick_open_opened: false,
            problems_popup_open: false,
            session: None,
            inspector_width: 320.0,
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn controller(&self) -> &NodeEffectsController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut NodeEffectsController {
        &mut self.controller
    }

    pub fn canvas(&self) -> &NodeCanvasState {
        &self.canvas
    }

    pub fn canvas_mut(&mut self) -> &mut NodeCanvasState {
        &mut self.canvas
    }

    pub fn choice_dropdown(&self) -> &ChoiceDropdownState {
        &self.choice_dropdown
    }

    pub fn choice_dropdown_mut(&mut self) -> &mut ChoiceDropdownState {
        &mut self.choice_dropdown
    }

    fn choice_items_and_current(&self, field: &str) -> (Vec<FormChoiceItem>, Option<String>) {
        let Some(session) = &self.session else {
            return (Vec::new(), None);
        };
        let Some(form) = self.controller.form(session.document()) else {
            return (Vec::new(), None);
        };
        let Some(row) = form.fields.into_iter().find(|f| f.name == field) else {
            return (Vec::new(), None);
        };
        let cur = row.value.and_then(|v| v.as_str().map(str::to_owned));
        (row.choice_items, cur)
    }

    pub fn open_choice_dropdown(&mut self, field: &str) -> bool {
        let (items, cur) = self.choice_items_and_current(field);
        if items.is_empty() {
            return false;
        }
        self.choice_dropdown.open(field, cur.as_deref(), &items);
        true
    }

    pub fn toggle_choice_dropdown(&mut self, field: &str) {
        let (items, cur) = self.choice_items_and_current(field);
        self.choice_dropdown.toggle(field, cur.as_deref(), &items);
    }

    pub fn select_choice_option(&mut self, field: &str, id: &str) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let changed =
            self.controller
                .set_selected_field(field, &Value::String(id.to_owned()), session);
        if self.choice_dropdown.is_open_for(field) {
            self.choice_dropdown.close();
        }
        changed
    }

    pub fn handle_choice_dropdown_key(&mut self, key: &str, key_char: Option<&str>) -> bool {
        let Some(field) = self.choice_dropdown.open_field.clone() else {
            return false;
        };
        let (items, _) = self.choice_items_and_current(&field);
        match self.choice_dropdown.handle_key(key, key_char, &items) {
            ChoiceDropdownKeyOutcome::Ignored => false,
            ChoiceDropdownKeyOutcome::Updated | ChoiceDropdownKeyOutcome::Cancelled => true,
            ChoiceDropdownKeyOutcome::Confirmed(id) => {
                if let Some(session) = self.session.as_ref() {
                    let _ = self
                        .controller
                        .set_selected_field(&field, &Value::String(id), session);
                }
                true
            }
        }
    }

    pub fn set_session(&mut self, mut session: DocumentSession) {
        self.controller.set_shown(true, Some(&mut session));
        self.session = Some(session);
    }

    pub fn session(&self) -> Option<&DocumentSession> {
        self.session.as_ref()
    }

    pub fn session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.session.as_mut()
    }

    pub fn take_session(&mut self) -> Option<DocumentSession> {
        self.session.take()
    }

    pub fn commit_session(&mut self) {
        if let Some(session) = self.session.as_mut() {
            self.controller.commit(session);
        }
    }

    pub fn set_inspector_width(&mut self, width: f32) {
        self.inspector_width = width.max(200.0);
    }

    pub fn graph_rename(&self) -> &GraphRenameBoxState {
        &self.graph_rename
    }

    pub fn open_graph_rename(&mut self, cx: &App) -> bool {
        if !self.controller.has_graph() {
            return false;
        }
        self.quick_open_opened = false;
        self.problems_popup_open = false;
        self.graph_rename = GraphRenameBoxState {
            opened: true,
            prompt: tr(&self.i18n, cx, "node-effects-graph-name").to_string(),
            text: self.controller.name().to_owned(),
            severity: String::new(),
            message: String::new(),
        };
        true
    }

    pub fn accept_graph_rename(&mut self, candidate: &str) -> bool {
        if !self.graph_rename.opened {
            return false;
        }
        self.graph_rename.text = candidate.to_owned();
        if let Some(problem) = self.controller.graph_name_problem(candidate) {
            self.graph_rename.severity = "error".to_owned();
            self.graph_rename.message = problem;
            return false;
        }
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        if self.controller.rename_graph(candidate, session) {
            self.graph_rename.opened = false;
            self.graph_rename.severity.clear();
            self.graph_rename.message.clear();
            return true;
        }
        false
    }

    pub fn cancel_graph_rename(&mut self) {
        self.graph_rename.opened = false;
        self.graph_rename.severity.clear();
        self.graph_rename.message.clear();
    }

    pub fn quick_open_opened(&self) -> bool {
        self.quick_open_opened
    }

    pub fn open_quick_open(&mut self) {
        self.graph_rename.opened = false;
        self.problems_popup_open = false;
        self.quick_open_opened = true;
    }

    pub fn close_quick_open(&mut self) {
        self.quick_open_opened = false;
    }

    pub fn problems_popup_open(&self) -> bool {
        self.problems_popup_open
    }

    pub fn open_problems_popup(&mut self) -> bool {
        if self.controller.problems().is_empty() {
            self.problems_popup_open = false;
            return false;
        }
        self.graph_rename.opened = false;
        self.quick_open_opened = false;
        self.problems_popup_open = true;
        true
    }

    pub fn close_problems_popup(&mut self) {
        self.problems_popup_open = false;
    }

    pub fn click_compare_badge(&mut self) -> bool {
        if !self.controller.shown() || !self.controller.video_preview() {
            return false;
        }
        let next = !self.controller.comparing_source();
        self.controller.set_comparing_source(next);
        true
    }

    pub fn handle_compare_key(&mut self) -> bool {
        self.click_compare_badge()
    }

    pub fn enter_node_effects(&mut self) {
        if let Some(session) = self.session.as_mut() {
            self.controller.set_shown(true, Some(session));
        } else {
            self.controller.set_shown(true, None);
        }
    }

    pub fn leave_node_effects(&mut self) {
        self.graph_rename.opened = false;
        self.quick_open_opened = false;
        self.problems_popup_open = false;
        self.controller.set_comparing_source(false);
        if let Some(session) = self.session.as_mut() {
            self.controller.set_shown(false, Some(session));
        } else {
            self.controller.set_shown(false, None);
        }
    }

    /// Starts a one-shot point pick on the Video canvas via [`VideoOverlayRegistry`] and writes
    /// the picked script coordinates back to `field`.
    pub fn begin_video_point_pick(&mut self, field: &str, cx: &mut Context<Self>) -> bool {
        self.controller.pick_point(field);
        if self.controller.picking_point().is_empty() {
            return false;
        }
        let weak = cx.entity().downgrade();
        let started = VideoOverlayRegistry::begin_point_pick_global(
            Some(Cow::Borrowed("node-effects-pick-point")),
            Box::new(move |picked, cx| {
                let _ = weak.update(cx, |this, cx| {
                    match (picked, this.session.as_mut()) {
                        (Some(pt), Some(session)) => {
                            let _ = this.controller.point_picked(pt.x, pt.y, session);
                        }
                        _ => this.controller.cancel_pick(),
                    }
                    cx.notify();
                });
            }),
            cx,
        );
        started.is_some()
    }

    fn sync_i18n(&mut self, cx: &App) {
        if let Some(entity) = &self.i18n {
            let generation = entity.read(cx).generation();
            if generation != self.cached_i18n_gen {
                self.title = tr(&self.i18n, cx, "node-effects-node-effects");
                self.cached_i18n_gen = generation;
            }
        }
    }

    fn render_mode_bar(&self, roles: &Roles, cx: &mut Context<Self>) -> gpui::AnyElement {
        let surface = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let accent_text = colour_to_rgba(roles.on_accent());
        let warning = colour_to_rgba(roles.warning());
        let danger = colour_to_rgba(roles.danger());

        let pill = with_i18n(&self.i18n, cx, |r| {
            mode_bar_problems_pill_i18n(&self.controller, r)
        });
        let pill_colour = if pill.worst_severity == "error" {
            danger
        } else {
            warning
        };

        let mut bar = div()
            .w_full()
            .flex()
            .flex_col()
            .bg(surface)
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .w_full()
                    .px(px(ThemeMetrics::SPACING[2]))
                    .py(px(ThemeMetrics::SPACING[1]))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(ThemeMetrics::SPACING[2]))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(ThemeMetrics::SPACING[2]))
                            .child(div().text_sm().text_color(text).child(
                                if self.controller.has_graph() {
                                    SharedString::from(self.controller.name())
                                } else {
                                    self.title.clone()
                                },
                            ))
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .border_1()
                                    .border_color(border)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(SharedString::from(self.canvas.zoom_percent_text())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(ThemeMetrics::SPACING[2]))
                            .child(
                                div()
                                    .id("node-graph-menu-button")
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .border_1()
                                    .border_color(border)
                                    .text_xs()
                                    .text_color(muted)
                                    .child(tr(&self.i18n, cx, "node-effects-more-options")),
                            )
                            .child(
                                div()
                                    .id("node-mode-problems-pill")
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(if pill.pill_enabled {
                                        with_alpha(pill_colour, 0.16)
                                    } else {
                                        with_alpha(muted, 0.08)
                                    })
                                    .border_1()
                                    .border_color(if pill.pill_enabled {
                                        pill_colour
                                    } else {
                                        border
                                    })
                                    .text_xs()
                                    .text_color(if pill.pill_enabled {
                                        pill_colour
                                    } else {
                                        muted
                                    })
                                    .when(pill.pill_enabled, |el| {
                                        el.cursor_pointer().on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                                if this.problems_popup_open {
                                                    this.close_problems_popup();
                                                } else {
                                                    this.open_problems_popup();
                                                }
                                                cx.notify();
                                            }),
                                        )
                                    })
                                    .child(SharedString::from(pill.label.clone())),
                            )
                            .child(
                                div()
                                    .id("node-mode-compare-badge")
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(if self.controller.comparing_source() {
                                        with_alpha(accent, 0.22)
                                    } else {
                                        with_alpha(muted, 0.12)
                                    })
                                    .text_xs()
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                            if this.click_compare_badge() {
                                                cx.notify();
                                            }
                                        }),
                                    )
                                    .child(if self.controller.comparing_source() {
                                        tr(&self.i18n, cx, "node-effects-source")
                                    } else {
                                        tr(&self.i18n, cx, "node-effects-preview")
                                    }),
                            )
                            .child(
                                div()
                                    .id("node-mode-apply")
                                    .px(px(10.0))
                                    .py(px(3.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(if pill.apply_enabled {
                                        accent
                                    } else {
                                        with_alpha(muted, 0.25)
                                    })
                                    .text_xs()
                                    .text_color(if pill.apply_enabled {
                                        accent_text
                                    } else {
                                        muted
                                    })
                                    .child(tr(&self.i18n, cx, "node-effects-apply")),
                            ),
                    ),
            );

        if self.problems_popup_open && !pill.rows.is_empty() {
            let mut list = div()
                .id("node-problems-popup-list")
                .max_h(px(220.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(ThemeMetrics::SPACING[2]))
                .py(px(ThemeMetrics::SPACING[1]))
                .border_t_1()
                .border_color(border)
                .child(
                    div()
                        .text_xs()
                        .text_color(text)
                        .child(SharedString::from(pill.popup_heading.clone())),
                );
            for row in &pill.rows {
                let glyph_colour = if row.severity == "error" {
                    danger
                } else {
                    warning
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(glyph_colour),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(SharedString::from(row.message.clone())),
                        ),
                );
            }
            bar = bar.child(list);
        }

        if !self.controller.export_notice().is_empty() {
            let notice_text = SharedString::from(self.controller.export_notice().to_owned());
            bar = bar.child(
                div()
                    .w_full()
                    .px(px(ThemeMetrics::SPACING[2]))
                    .py(px(4.0))
                    .bg(with_alpha(accent, 0.12))
                    .border_t_1()
                    .border_color(border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(text).child(notice_text))
                    .child(
                        div()
                            .id("node-export-notice-dismiss")
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .text_xs()
                            .text_color(accent)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.dismiss_export_notice();
                                    cx.notify();
                                }),
                            )
                            .child(tr(&self.i18n, cx, "node-effects-dismiss")),
                    ),
            );
        }

        bar.into_any_element()
    }

    fn render_canvas(&self, roles: &Roles, cx: &App) -> gpui::AnyElement {
        let bg = colour_to_rgba(roles.background());
        let panel = colour_to_rgba(roles.panel());
        let field = colour_to_rgba(roles.field());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let warning = colour_to_rgba(roles.warning());
        let danger = colour_to_rgba(roles.danger());

        let trust_visible = self.canvas.trust_bar_visible(&self.controller);
        let mut root = div().flex_1().h_full().flex().flex_col().bg(bg);

        if trust_visible {
            root =
                root.child(
                    div()
                        .w_full()
                        .h(px(TRUST_BAR_HEIGHT as f32))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .bg(with_alpha(warning, 0.18))
                        .border_b_1()
                        .border_color(warning)
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(text).child(SharedString::from(
                            with_i18n(&self.i18n, cx, |r| {
                                self.canvas.trust_asking_text_i18n(&self.controller, r)
                            }),
                        )))
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(accent)
                                .text_xs()
                                .text_color(colour_to_rgba(roles.on_accent()))
                                .child(tr(&self.i18n, cx, "node-effects-preview")),
                        ),
                );
        }

        let nodes = self.controller.nodes();
        let frames = self.controller.frames();
        let selection: BTreeSet<&str> = self
            .controller
            .selection()
            .iter()
            .map(String::as_str)
            .collect();

        let mut stage = div()
            .id("node-canvas-stage")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .p(px(ThemeMetrics::SPACING[2]))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]));

        if !frames.is_empty() {
            let mut frame_row = div().flex().flex_row().flex_wrap().gap(px(8.0));
            for f in &frames {
                frame_row = frame_row.child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(border)
                        .bg(with_alpha(panel, 0.6))
                        .text_xs()
                        .text_color(muted)
                        .child(SharedString::from(f.title.clone())),
                );
            }
            stage = stage.child(frame_row);
        }

        let mut cards = div().flex().flex_row().flex_wrap().gap(px(12.0));
        for n in &nodes {
            let selected = selection.contains(n.id.as_str());
            let w = card_width(n) as f32;
            let h = card_height(n) as f32;
            let card_border = if selected {
                accent
            } else if n.problem_severity == "error" {
                danger
            } else if n.problem {
                warning
            } else if n.bypass {
                muted
            } else {
                border
            };

            let mut card = div()
                .w(px(w))
                .min_h(px(h))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(panel)
                .border_1()
                .border_color(card_border)
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .px(px(8.0))
                        .py(px(4.0))
                        .bg(with_alpha(field, 0.7))
                        .border_b_1()
                        .border_color(border)
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .text_color(text)
                                .child(SharedString::from(n.title.clone())),
                        )
                        .when(n.bypass, |hdr| {
                            hdr.child(
                                div()
                                    .px(px(4.0))
                                    .py(px(1.0))
                                    .rounded(px(3.0))
                                    .bg(with_alpha(muted, 0.25))
                                    .text_xs()
                                    .text_color(muted)
                                    .child(tr(&self.i18n, cx, "node-effects-bypassed")),
                            )
                        }),
                );

            if !n.collapsed {
                let row_text = if n.bypass {
                    with_alpha(text, 0.5)
                } else {
                    text
                };
                let field_label_col = if n.bypass {
                    with_alpha(muted, 0.5)
                } else {
                    muted
                };
                for cf in &n.fields {
                    card = card.child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .flex()
                            .flex_row()
                            .justify_between()
                            .gap(px(6.0))
                            .text_xs()
                            .child(
                                div()
                                    .text_color(field_label_col)
                                    .child(SharedString::from(cf.label.clone())),
                            )
                            .child(
                                div()
                                    .text_color(row_text)
                                    .child(SharedString::from(cf.text.clone())),
                            ),
                    );
                }
                for inp in &n.inputs {
                    card = card.child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .flex()
                            .flex_row()
                            .justify_between()
                            .text_xs()
                            .text_color(row_text)
                            .child(SharedString::from(inp.name.clone()))
                            .child(SharedString::from(if inp.wired {
                                "●".to_owned()
                            } else {
                                inp.constant.clone()
                            })),
                    );
                }
                for out in &n.outputs {
                    card = card.child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .flex()
                            .flex_row()
                            .justify_end()
                            .text_xs()
                            .text_color(muted)
                            .child(SharedString::from(format!("{} ○", out.name))),
                    );
                }
            }
            cards = cards.child(card);
        }
        stage = stage.child(cards);

        if self.canvas.minimap_shown {
            stage = stage.child(
                div()
                    .w(px(MINIMAP_WIDTH as f32))
                    .h(px(MINIMAP_HEIGHT as f32))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(with_alpha(panel, 0.9))
                    .border_1()
                    .border_color(border)
                    .p(px(4.0))
                    .text_xs()
                    .text_color(muted)
                    .child(tr(&self.i18n, cx, "node-effects-minimap")),
            );
        }

        if self.canvas.add_popup.open {
            let (rows, lead_text) = with_i18n(&self.i18n, cx, |r| {
                (
                    self.canvas.add_popup.rows_i18n(&self.controller, r),
                    self.canvas.add_popup.lead_text_i18n(&self.controller, r),
                )
            });
            let mut list = div()
                .w(px(320.0))
                .p(px(8.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(panel)
                .border_1()
                .border_color(accent)
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(SharedString::from(lead_text)),
                );
            for row in rows.into_iter().take(8) {
                let colour = if row.kind == AddPopupRowKind::Heading {
                    muted
                } else {
                    text
                };
                list = list.child(
                    div()
                        .text_xs()
                        .text_color(colour)
                        .child(SharedString::from(row.title)),
                );
            }
            stage = stage.child(list);
        }

        root.child(stage).into_any_element()
    }

    fn render_inspector(&self, roles: &Roles, cx: &mut Context<Self>) -> gpui::AnyElement {
        let panel = colour_to_rgba(roles.panel());
        let field = colour_to_rgba(roles.field());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let danger = colour_to_rgba(roles.danger());

        let mut col = div()
            .id("node-inspector-panel")
            .w(px(self.inspector_width))
            .h_full()
            .overflow_y_scroll()
            .bg(panel)
            .border_l_1()
            .border_color(border)
            .p(panel_padding_px())
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]));

        let Some(session) = &self.session else {
            return col
                .child(div().text_xs().text_color(muted).child(tr(
                    &self.i18n,
                    cx,
                    "node-effects-no-graph",
                )))
                .into_any_element();
        };

        let Some(form) = self.controller.form(session.document()) else {
            return col
                .child(div().text_xs().text_color(muted).child(tr(
                    &self.i18n,
                    cx,
                    "node-effects-select-a-node-to-see",
                )))
                .into_any_element();
        };
        let inspector = self.controller.inspector(session.document());
        let layout = with_i18n(&self.i18n, cx, |r| {
            compute_inspector_layout_i18n(
                &form,
                inspector.as_ref(),
                self.inspector_width,
                self.controller.trusted(),
                r,
            )
        });

        col = col.child(
            div()
                .text_sm()
                .text_color(text)
                .child(SharedString::from(layout.header_title)),
        );

        if let Some(insp) = &inspector {
            let mut summary_row = div().flex().flex_row().flex_wrap().gap(px(2.0));
            for seg in format_inline_code(&insp.summary) {
                if seg.is_code {
                    summary_row = summary_row.child(
                        div()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .bg(field)
                            .text_xs()
                            .text_color(text)
                            .child(SharedString::from(seg.text)),
                    );
                } else {
                    summary_row = summary_row.child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(SharedString::from(seg.text)),
                    );
                }
            }
            col = col.child(summary_row);
        }

        for (field_row, computed) in form.fields.iter().zip(layout.fields.iter()) {
            let mut item = div().flex().flex_col().gap(px(2.0));
            let current_str = field_row.value.as_ref().and_then(|v| v.as_str());
            let choice_interactive =
                !field_row.mixed && field_row.from.is_empty() && !field_row.choice_items.is_empty();

            let control_el: gpui::AnyElement =
                if choice_interactive && computed.control == FieldControlKind::SegmentedChoices {
                    let mut segs = div()
                        .flex_1()
                        .min_h(px(computed.control_height))
                        .flex()
                        .flex_row()
                        .gap(px(2.0));
                    for opt in &field_row.choice_items {
                        let active = current_str == Some(opt.id.as_str());
                        let field_name = field_row.name.clone();
                        let opt_id = opt.id.clone();
                        segs = segs.child(
                            div()
                                .id(SharedString::from(format!(
                                    "node-seg-{}-{}",
                                    field_row.name, opt.id
                                )))
                                .flex_1()
                                .h(px(computed.control_height))
                                .px(px(6.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(if active { accent } else { field })
                                .border_1()
                                .border_color(if active { accent } else { border })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(if active { on_accent } else { text })
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                        if this.select_choice_option(&field_name, &opt_id) {
                                            cx.notify();
                                        }
                                    }),
                                )
                                .child(SharedString::from(opt.label.clone())),
                        );
                    }
                    segs.into_any_element()
                } else if choice_interactive && computed.control == FieldControlKind::ChoiceList {
                    let value_label = current_str
                        .and_then(|cur| field_row.choice_items.iter().find(|c| c.id == cur))
                        .map(|opt| match &opt.group {
                            Some(grp) => format!("{grp} · {}", opt.label),
                            None => opt.label.clone(),
                        })
                        .unwrap_or_else(|| {
                            field_row
                                .value
                                .as_ref()
                                .map(std::string::ToString::to_string)
                                .unwrap_or_default()
                        });
                    let is_open = self.choice_dropdown.is_open_for(&field_row.name);
                    let field_name = field_row.name.clone();
                    div()
                        .id(SharedString::from(format!(
                            "node-choice-trigger-{}",
                            field_row.name
                        )))
                        .flex_1()
                        .h(px(computed.control_height))
                        .px(px(6.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(field)
                        .border_1()
                        .border_color(if is_open {
                            accent
                        } else if computed.problem.is_some() {
                            danger
                        } else {
                            border
                        })
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(text)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.toggle_choice_dropdown(&field_name);
                                cx.notify();
                            }),
                        )
                        .child(SharedString::from(value_label))
                        .child(
                            div()
                                .text_color(muted)
                                .child(if is_open { "▴" } else { "▾" }),
                        )
                        .into_any_element()
                } else {
                    let value_label = if field_row.mixed {
                        tr(&self.i18n, cx, "node-effects-mixed").to_string()
                    } else if !field_row.from.is_empty() {
                        field_row.from.clone()
                    } else if let Some(cur) = current_str
                        && let Some(opt) = field_row.choice_items.iter().find(|c| c.id == cur)
                    {
                        match &opt.group {
                            Some(grp) => format!("{grp} · {}", opt.label),
                            None => opt.label.clone(),
                        }
                    } else {
                        field_row
                            .value
                            .as_ref()
                            .map(std::string::ToString::to_string)
                            .unwrap_or_default()
                    };
                    div()
                        .flex_1()
                        .h(px(computed.control_height))
                        .px(px(6.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(field)
                        .border_1()
                        .border_color(if computed.problem.is_some() {
                            danger
                        } else {
                            border
                        })
                        .flex()
                        .items_center()
                        .text_xs()
                        .text_color(text)
                        .child(SharedString::from(value_label))
                        .into_any_element()
                };

            item = item.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(layout.label_width))
                            .text_xs()
                            .text_color(text)
                            .child(SharedString::from(computed.display_label.clone())),
                    )
                    .child(control_el),
            );

            if choice_interactive
                && computed.control == FieldControlKind::ChoiceList
                && self.choice_dropdown.is_open_for(&field_row.name)
            {
                let rows = self.choice_dropdown.rows(&field_row.choice_items);
                let search_placeholder = tr(&self.i18n, cx, "nodes-choice-search-placeholder");
                let no_matches = tr(&self.i18n, cx, "nodes-choice-no-matches");
                let search_el = if self.choice_dropdown.search.is_empty() {
                    div().text_xs().text_color(muted).child(search_placeholder)
                } else {
                    div()
                        .text_xs()
                        .text_color(text)
                        .child(SharedString::from(self.choice_dropdown.search.clone()))
                };

                let mut list = div()
                    .id(SharedString::from(format!(
                        "node-choice-list-{}",
                        field_row.name
                    )))
                    .max_h(px(260.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(1.0));

                if rows.is_empty() {
                    list = list.child(
                        div()
                            .px(px(6.0))
                            .py(px(4.0))
                            .text_xs()
                            .text_color(muted)
                            .child(no_matches),
                    );
                } else {
                    for (idx, row) in rows.iter().enumerate() {
                        match row.kind {
                            ChoiceDropdownRowKind::GroupHeading => {
                                list = list.child(
                                    div()
                                        .px(px(6.0))
                                        .pt(px(5.0))
                                        .pb(px(2.0))
                                        .text_xs()
                                        .text_color(accent)
                                        .child(SharedString::from(row.label.clone())),
                                );
                            }
                            ChoiceDropdownRowKind::Option => {
                                let is_highlighted = idx == self.choice_dropdown.highlighted_index;
                                let is_selected = current_str == Some(row.id.as_str());
                                let field_name = field_row.name.clone();
                                let opt_id = row.id.clone();
                                let muted_id = row.tooltip_id.clone().unwrap_or_default();
                                let prefix = if is_selected { "✓ " } else { "" };
                                list = list.child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "node-choice-opt-{}-{}",
                                            field_row.name, row.id
                                        )))
                                        .px(px(6.0))
                                        .py(px(3.0))
                                        .rounded(px(ThemeMetrics::RADIUS))
                                        .bg(if is_highlighted {
                                            with_alpha(accent, 0.22)
                                        } else {
                                            panel
                                        })
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .text_xs()
                                        .cursor_pointer()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(
                                                move |this, _: &MouseDownEvent, _window, cx| {
                                                    if this
                                                        .select_choice_option(&field_name, &opt_id)
                                                    {
                                                        cx.notify();
                                                    }
                                                },
                                            ),
                                        )
                                        .child(div().text_color(text).child(SharedString::from(
                                            format!("{prefix}{}", row.label),
                                        )))
                                        .child(
                                            div()
                                                .text_color(muted)
                                                .child(SharedString::from(muted_id)),
                                        ),
                                );
                            }
                        }
                    }
                }

                let mut popup = div()
                    .w_full()
                    .p(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(raised)
                    .border_1()
                    .border_color(accent)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .w_full()
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(field)
                            .border_1()
                            .border_color(border)
                            .child(search_el),
                    )
                    .child(list);

                if let Some(hl) = self
                    .choice_dropdown
                    .highlighted_option(&field_row.choice_items)
                    && let Some(tip_id) = hl.tooltip_id
                {
                    popup = popup.child(
                        div()
                            .pt(px(3.0))
                            .border_t_1()
                            .border_color(border)
                            .flex()
                            .flex_row()
                            .justify_between()
                            .text_xs()
                            .text_color(muted)
                            .child(SharedString::from(hl.label))
                            .child(SharedString::from(tip_id)),
                    );
                }

                item = item.child(popup);
            }

            if let Some(problem) = &computed.problem {
                item = item.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(SharedString::from(problem.clone())),
                );
            } else if computed.range_visible {
                item = item.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(SharedString::from(computed.range_text.clone())),
                );
            }

            if let Some(trust) = &computed.trust_notice {
                item = item.child(
                    div()
                        .text_xs()
                        .text_color(accent)
                        .child(SharedString::from(trust.clone())),
                );
            }
            col = col.child(item);
        }

        if layout.show_values_section
            && let Some(insp) = &inspector
            && !insp.outputs.is_empty()
        {
            col = col.child(
                div()
                    .pt(px(6.0))
                    .border_t_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(tr(&self.i18n, cx, "node-effects-outputs")),
            );
            for (name, ptype) in &insp.outputs {
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .text_xs()
                        .text_color(text)
                        .child(SharedString::from(name.clone()))
                        .child(SharedString::from(ptype.clone())),
                );
            }
        }

        col.into_any_element()
    }
}

impl Focusable for NodePanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Panel for NodePanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_i18n(cx);
        self.title.clone()
    }
}

impl BasePanel for NodePanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_NODE_EFFECTS
    }
}

impl Render for NodePanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_i18n(cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;

        if !self.controller.has_graph() {
            return EmptyStateView::new(tr(&self.i18n, cx, "node-effects-this-file-has-no-node"))
                .into_any_element();
        }

        div()
            .id("node-effects-panel")
            .size_full()
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.background()))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                if event.keystroke.key == "escape" {
                    if this.problems_popup_open {
                        this.close_problems_popup();
                        cx.notify();
                        return;
                    }
                    if this.graph_rename.opened {
                        this.cancel_graph_rename();
                        cx.notify();
                        return;
                    }
                }
                if event.keystroke.key == "\\"
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.platform
                    && this.handle_compare_key()
                {
                    cx.notify();
                    return;
                }
                if this.handle_choice_dropdown_key(
                    event.keystroke.key.as_str(),
                    event.keystroke.key_char.as_deref(),
                ) {
                    cx.notify();
                    return;
                }
                if let Some(mut session) = this.session.take() {
                    let handled = this.canvas.handle_key(
                        &event.keystroke,
                        &mut this.controller,
                        &mut session,
                    );
                    this.session = Some(session);
                    if handled {
                        cx.notify();
                    }
                }
            }))
            .child(self.render_mode_bar(roles, cx))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_row()
                    .child(self.render_canvas(roles, cx))
                    .child(self.render_inspector(roles, cx)),
            )
            .into_any_element()
    }
}

/// Panel registration for the Node effects mode panel in `hikari-shell`.
pub struct NodePanelRegistration;

impl PanelRegistration for NodePanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_NODE_EFFECTS, "node-effects-node-effects");
        desc.preferred_placement = DockPlacement::Bottom;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_TOGGLE_NODE_EFFECTS"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let i18n = i18n.clone();
        let entity = cx.new(|cx| NodePanelView::new(Some(i18n), cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// Filterable GPUI Node Graph shortcuts reference view backed by [`Keymap`] (`HotkeyWindow::NodeGraph`).
pub struct NodeShortcutsView {
    keymap: Keymap,
    scope_filter: Option<HotkeyWindow>,
    search: String,
    focus_handle: FocusHandle,
}

impl NodeShortcutsView {
    pub fn new(keymap: Keymap, cx: &mut Context<Self>) -> Self {
        Self {
            keymap,
            scope_filter: Some(HotkeyWindow::NodeGraph),
            search: String::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn set_scope_filter(&mut self, scope: Option<HotkeyWindow>) {
        self.scope_filter = scope;
    }

    pub fn set_search(&mut self, query: impl Into<String>) {
        self.search = query.into();
    }

    pub fn visible_rows(&self) -> Vec<(String, String, String)> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out = Vec::new();
        for b in self.keymap.all_bindings() {
            if let Some(scope) = self.scope_filter
                && b.window != scope
            {
                continue;
            }
            let title = b
                .legacy_id
                .and_then(hotkey_name)
                .unwrap_or(&b.action)
                .to_owned();
            let shortcut = display_shortcut(&b.accel);
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {}",
                    title,
                    b.action,
                    b.window.toml_table_name(),
                    shortcut
                )
                .to_ascii_lowercase();
                if !hay.contains(&q) {
                    continue;
                }
            }
            out.push((b.window.toml_table_name().to_owned(), title, shortcut));
        }
        out
    }
}

impl Focusable for NodeShortcutsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NodeShortcutsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let field = colour_to_rgba(roles.field());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());

        let shortcuts_label = tr(&None, cx, "options-shortcuts");
        let heading = match self.scope_filter {
            Some(HotkeyWindow::NodeGraph) => {
                format!(
                    "{shortcuts_label} · {}",
                    tr(&None, cx, "options-node-graph")
                )
            }
            _ if !self.search.is_empty() => format!("{shortcuts_label} · “{}”", self.search),
            _ => format!("{shortcuts_label} · {}", tr(&None, cx, "options-all")),
        };

        let mut list = div()
            .id("node-shortcuts-view")
            .size_full()
            .overflow_y_scroll()
            .p(panel_padding_px())
            .bg(bg)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .pb(px(6.0))
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .text_color(text)
                    .child(SharedString::from(heading)),
            );

        for (scope, title, shortcut) in self.visible_rows().into_iter().take(24) {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(field)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(SharedString::from(scope)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text)
                                    .child(SharedString::from(title)),
                            ),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(text)
                            .child(SharedString::from(shortcut)),
                    ),
            );
        }

        list.into_any_element()
    }
}
