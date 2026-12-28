use super::*;

impl EditorPanel {
    fn label(&self, key: &str, cx: &App) -> impl IntoElement + use<> {
        let roles = active_theme(cx).roles;
        div()
            .flex_none()
            .type_role(TypeRole::SMALL, cx)
            .text_color(colour_to_rgba(roles.muted()))
            .child(self.tr(key, cx))
    }

    fn slot(&self, key: Option<&str>, id: &'static str, cx: &App) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_row_for(self.layout_dir)
            .items_center()
            .gap(px(LABEL_SPACING))
            .children(key.map(|k| self.label(k, cx)))
    }

    pub(super) fn holding_focus(
        &self,
        field: EditorFocusField,
        control: Stateful<Div>,
    ) -> Stateful<Div> {
        if self.focused_field == field {
            control.track_focus(&self.controls_focus)
        } else {
            control
        }
    }

    fn time_box(
        &self,
        role: TimeFieldRole,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable()
            && self.state.has_line()
            && (role == TimeFieldRole::Start || self.state.has_end());
        let input = self.time_inputs[role as usize].clone();
        let focused = input.read(cx).is_focused(window);
        let tabbed = tab_focused(input.read(cx).focus_handle_ref(), window, cx);
        let pending = self.field_pending(field);
        let warning = match role {
            TimeFieldRole::Start => self.state.start_warning(),
            TimeFieldRole::End => self.state.end_warning(),
            TimeFieldRole::Duration => self.state.duration_warning(),
        };
        let ink = if !enabled {
            roles.disabled()
        } else if warning || pending {
            roles.warning()
        } else {
            roles.text()
        };
        let look = FieldLook {
            enabled,
            focused,
            tabbed,
            open: false,
            pending,
            hover_fill: false,
        };
        let tip = SharedString::from(self.field_tooltip(field, cx));
        let el = field_background(field.name(), look, roles.field(), cx)
            .h(px(self.inspector_heights.text_field))
            .px(px(FIELD_INSET))
            .type_role(TypeRole::SMALL, cx)
            .text_color(colour_to_rgba(ink))
            .child(input)
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.wheel_on_time(role, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let column = this.time_inputs[role as usize]
                        .read(cx)
                        .utf16_at_window_point(event.position);
                    this.right_press_time_field(
                        role,
                        column,
                        f32::from(event.position.x) as i32,
                        f32::from(event.position.y) as i32,
                        cx,
                    );
                    this.time_inputs[role as usize].update(cx, |i, cx| i.focus(window, cx));
                    cx.stop_propagation();
                }),
            );
        with_tip(el, tip)
    }

    fn right_drag_listeners(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (moving, releasing) = (cx.entity(), cx.entity());
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    let Some(field) = captured_drag(&moving, phase, cx) else {
                        return;
                    };
                    cx.stop_propagation();
                    let (x, y) = (event.position.x, event.position.y);
                    moving.update(cx, |this, cx| {
                        if event.pressed_button != Some(MouseButton::Right) {
                            this.cancel_field_drag(field);
                            return;
                        }
                        this.drag_field_to(
                            field,
                            f32::from(x) as i32,
                            f32::from(y) as i32,
                            window,
                            cx,
                        );
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if event.button != MouseButton::Right {
                        return;
                    }
                    if let Some(field) = captured_drag(&releasing, phase, cx) {
                        releasing.update(cx, |this, cx| {
                            this.release_field(field, event.position, window, cx);
                        });
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn wheel_on_time(
        &mut self,
        role: TimeFieldRole,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notches = wheel_notches(event.delta, &mut self.wheel_rest);
        if notches == 0 {
            return;
        }
        let column = self.time_inputs[role as usize]
            .read(cx)
            .utf16_at_window_point(event.position);
        self.wheel_time_field(role, column, notches, cx);
        self.mirror_field_inputs(window, cx);
        cx.stop_propagation();
    }

    fn number_box(
        &self,
        n: usize,
        field: EditorFocusField,
        icon_role: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let input = self.number_inputs[n].clone();
        let focused = input.read(cx).is_focused(window);
        let tabbed = tab_focused(input.read(cx).focus_handle_ref(), window, cx);
        let pending = self.field_pending(field);
        let slot = match field {
            EditorFocusField::MarginLeft => Some(MarginSlot::Left),
            EditorFocusField::MarginRight => Some(MarginSlot::Right),
            EditorFocusField::MarginVertical => Some(MarginSlot::Vertical),
            _ => None,
        };
        let hint = slot
            .filter(|s| !focused && self.margin_hint_visible(*s))
            .map(|s| SharedString::from(self.margin_hint(s).to_owned()));
        let ink = if hint.is_some() {
            Colour::from_rgba(0, 0, 0, 0)
        } else if !enabled {
            roles.disabled()
        } else if pending {
            roles.warning()
        } else {
            roles.text()
        };
        let look = FieldLook {
            enabled,
            focused,
            tabbed,
            open: false,
            pending,
            hover_fill: false,
        };
        let tip = SharedString::from(self.field_tooltip(field, cx));
        let (left, right) = if icon_role.is_some() {
            (4.0 + 16.0 + 2.0, 4.0)
        } else {
            (LAYER_INSET, LAYER_INSET)
        };
        let el = field_background(field.name(), look, roles.field(), cx)
            .h(px(self.inspector_heights.text_field))
            .pl(px(left))
            .pr(px(right))
            .type_role(TypeRole::SMALL, cx)
            .text_color(colour_to_rgba(ink))
            .children(icon_role.map(|role| {
                div()
                    .absolute()
                    .left(px(3.0))
                    .top(px((self.inspector_heights.text_field - 2.0 - 16.0) / 2.0))
                    .child(icon(role, 16.0, enabled, window, cx))
            }))
            .child(input)
            .children(hint.map(|h| {
                let high_contrast = active_theme(cx).theme_type.is_high_contrast();
                div()
                    .absolute()
                    .left(px(left - 1.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .items_center()
                    .italic()
                    .when(!high_contrast, |el| el.opacity(0.65))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(h)
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                let notches = wheel_notches(event.delta, &mut this.wheel_rest);
                if notches != 0 {
                    this.wheel_number_field(n, notches, cx);
                    this.mirror_field_inputs(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.right_press_number_field(
                        n,
                        f32::from(event.position.x) as i32,
                        f32::from(event.position.y) as i32,
                        cx,
                    );
                    this.number_inputs[n].update(cx, |i, cx| i.focus(window, cx));
                    cx.stop_propagation();
                }),
            );
        with_tip(el, tip)
    }

    fn choice_combo(
        &self,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.field_enabled(field);
        let tabbed = self.is_tabbed_to(field, window, cx);
        let look = FieldLook {
            enabled,
            focused: false,
            tabbed,
            open: self.open_dropdown == Some(field),
            pending: false,
            hover_fill: true,
        };
        let (label, tip, value, anchor, minimum) = match field {
            EditorFocusField::Status => (
                self.tr("grid-status", cx),
                self.tr("editor-line-status", cx),
                self.status_text(cx),
                self.anchors.status.clone(),
                self.status_minimum(window, cx),
            ),
            _ => (
                self.tr("editor-style", cx),
                self.tr("editor-line-style", cx),
                SharedString::from(self.state.style().to_owned()),
                self.anchors.style.clone(),
                STYLE_MINIMUM,
            ),
        };
        let el = self
            .holding_focus(
                field,
                field_background(field.name(), look, roles.raised(), cx),
            )
            .flex_grow(1.0)
            .min_w(px(minimum))
            .map(|el| {
                if self.layout_dir.is_rtl() {
                    el.pl(px(COMBO_RIGHT_PADDING)).pr(px(STYLE_INSET))
                } else {
                    el.pl(px(STYLE_INSET)).pr(px(COMBO_RIGHT_PADDING))
                }
            })
            .flex()
            .items_center()
            .type_role(TypeRole::SMALL, cx)
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .a11y_combobox(label, value.clone(), false)
            .child(div().truncate().child(value))
            .child(
                div()
                    .absolute()
                    .map(|el| {
                        if self.layout_dir.is_rtl() {
                            el.left(px(8.0))
                        } else {
                            el.right(px(8.0))
                        }
                    })
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .items_center()
                    .child(chevron(if enabled {
                        roles.muted()
                    } else {
                        roles.disabled()
                    })),
            )
            .child(record_field_bounds(&anchor))
            .when(enabled, |el| {
                el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.focused_field = field;
                    this.open_list(field, cx);
                }))
            });
        if self.open_dropdown == Some(field) {
            return el;
        }
        with_tip(el, tip)
    }

    fn value_box(
        &self,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.field_enabled(field);
        let (input, anchor, tip_key) = match field {
            EditorFocusField::Actor => (
                self.actor_input.clone(),
                self.anchors.actor.clone(),
                "editor-line-actor-label-does-not",
            ),
            EditorFocusField::Speaker => (
                self.speaker_input.clone(),
                self.anchors.speaker.clone(),
                "editor-line-speaker",
            ),
            _ => (
                self.effect_input.clone(),
                self.anchors.effect.clone(),
                "editor-line-effect-used-to-mark",
            ),
        };
        let focused = input.read(cx).is_focused(window);
        let tabbed = tab_focused(input.read(cx).focus_handle_ref(), window, cx);
        let open = self.open_dropdown == Some(field);
        let look = FieldLook {
            enabled,
            focused,
            tabbed,
            open,
            pending: false,
            hover_fill: false,
        };
        let el = field_background(field.name(), look, roles.field(), cx)
            .flex_grow(1.0)
            .h(px(self.inspector_heights.value_box))
            .min_w(px(VALUE_BOX_MINIMUM))
            .map(|el| {
                if self.layout_dir.is_rtl() {
                    el.pl(px(COMBO_RIGHT_PADDING)).pr(px(EDITABLE_INSET))
                } else {
                    el.pl(px(EDITABLE_INSET)).pr(px(COMBO_RIGHT_PADDING))
                }
            })
            .ui_font(cx)
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .child(input)
            .child(record_field_bounds(&anchor))
            .child(
                div()
                    .id(SharedString::from(format!("{}Chevron", field.name())))
                    .absolute()
                    .map(|el| {
                        if self.layout_dir.is_rtl() {
                            el.left(px(0.0))
                        } else {
                            el.right(px(0.0))
                        }
                    })
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .w(px(COMBO_RIGHT_PADDING))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(chevron(if enabled {
                        roles.muted()
                    } else {
                        roles.disabled()
                    }))
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_list(field, cx);
                        }))
                    }),
            );
        if open {
            return el;
        }
        with_tip(el, self.tr(tip_key, cx))
    }

    fn check_box(
        &self,
        field: EditorFocusField,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let enabled = self.field_enabled(field);
        let (on, label) = match field {
            EditorFocusField::Forced => (self.state.details().forced, "grid-forced"),
            EditorFocusField::Sound => (self.state.details().sound, "grid-sound-description"),
            _ => (self.state.comment(), "editor-comment"),
        };
        let label = self.tr(label, cx);
        let focused = self.is_tabbed_to(field, window, cx);
        let fill = if on && enabled {
            roles.accent()
        } else {
            roles.field()
        };
        let border = if !enabled {
            roles.disabled()
        } else if on {
            roles.accent()
        } else {
            roles.control()
        };
        let ink = if enabled {
            roles.on_accent()
        } else {
            roles.disabled()
        };
        let tip = SharedString::from(self.field_tooltip(field, cx));
        let hover = roles.hover();
        let indicator = div()
            .relative()
            .flex_none()
            .size(px(14.0))
            .rounded(px(3.0))
            .bg(colour_to_rgba(fill))
            .border_1()
            .border_color(colour_to_rgba(border))
            .when(on, |el| el.child(check_mark(ink)))
            .when(focused, |el| {
                el.child(focus_outline(
                    ThemeMetrics::RADIUS,
                    1.0,
                    &ControlColours::active(cx),
                ))
            });
        let el = self
            .holding_focus(field, div().id(field.name()))
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .type_role(TypeRole::SMALL, cx)
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .a11y_checkbox(label.clone(), on)
            .child(indicator)
            .child(label)
            .when(enabled, |el| {
                el.group(field.name())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.focused_field = field;
                        window.focus(&this.controls_focus, cx);
                        this.toggle_box(field, cx);
                    }))
                    .hover(move |s| s.text_color(colour_to_rgba(roles.text())))
                    .active(move |s| s.text_color(colour_to_rgba(hover)))
            });
        with_tip(el, tip)
    }

    pub(in crate::panel) fn render_inspector(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let layout = self.inspector_layout();
        let wide = layout.step == InspectorStep::Wide;
        let editable = self.state.editable() && self.state.has_line();

        let start = self.slot(Some("editor-start"), "startSlot", cx).child(
            self.time_box(TimeFieldRole::Start, EditorFocusField::Start, window, cx)
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let end = self.slot(Some("editor-end"), "endSlot", cx).child(
            self.time_box(TimeFieldRole::End, EditorFocusField::End, window, cx)
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let duration = self
            .slot(Some("editor-duration"), "durationSlot", cx)
            .child(
                self.time_box(
                    TimeFieldRole::Duration,
                    EditorFocusField::Duration,
                    window,
                    cx,
                )
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
            );
        let edit_style = self.tr("editor-edit-style", cx);
        let edit_tip = self.tr("editor-edits-the-current-line-s", cx);
        let style = self.slot(Some("editor-style"), "styleSlot", cx).child(
            div()
                .flex()
                .flex_row_for(self.layout_dir)
                .flex_grow(1.0)
                .items_center()
                .gap(px(BOX_SPACING))
                .child(self.choice_combo(EditorFocusField::StyleChoice, window, cx))
                .child(
                    self.holding_focus(
                        EditorFocusField::StyleEdit,
                        tool_button(
                            "styleEditButton",
                            "edit",
                            edit_style,
                            edit_tip,
                            ToolState {
                                enabled: self.state.has_line() && self.state.ass_fields(),
                                checked: false,
                            },
                            window,
                            cx,
                        ),
                    )
                    .when(
                        self.is_tabbed_to(EditorFocusField::StyleEdit, window, cx),
                        |el| el.child(tool_focus_outline(cx)),
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.request_edit_style(Some(window), cx);
                        },
                    )),
                ),
        );
        let actor = self
            .slot(Some("editor-actor"), "actorSlot", cx)
            .child(self.value_box(EditorFocusField::Actor, window, cx));
        let effect = self
            .slot(Some("editor-effect"), "effectSlot", cx)
            .child(self.value_box(EditorFocusField::Effect, window, cx));
        let layer = self.slot(Some("editor-layer"), "layerSlot", cx).child(
            self.number_box(0, EditorFocusField::Layer, None, window, cx)
                .min_w(px(LAYER_MINIMUM))
                .flex_grow(1.0)
                .flex_basis(px(0.0)),
        );
        let mut margins = div()
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_grow(1.0)
            .gap(px(BOX_SPACING));
        for (n, field, role) in [
            (1, EditorFocusField::MarginLeft, "margin-left"),
            (2, EditorFocusField::MarginRight, "margin-right"),
            (3, EditorFocusField::MarginVertical, "margin-vertical"),
        ] {
            margins = margins.child(
                self.number_box(n, field, Some(role), window, cx)
                    .min_w(px(MARGIN_MINIMUM))
                    .flex_grow(1.0)
                    .flex_basis(px(0.0)),
            );
        }
        let margins = self
            .slot(Some("editor-margins"), "marginsSlot", cx)
            .child(margins);
        let comment = self.slot(None, "commentSlot", cx).child(self.check_box(
            EditorFocusField::Comment,
            window,
            cx,
        ));
        let _ = editable;

        let mut slots: Vec<(InspectorSlot, Stateful<Div>)> = vec![
            (InspectorSlot::Start, start),
            (InspectorSlot::End, end),
            (InspectorSlot::Duration, duration),
            (InspectorSlot::Style, style),
            (InspectorSlot::Actor, actor),
            (InspectorSlot::Effect, effect),
            (InspectorSlot::Layer, layer),
            (InspectorSlot::Margins, margins),
            (InspectorSlot::Comment, comment),
        ];
        if self.shows_details_row() {
            let speaker = self
                .slot(Some("grid-speaker"), "speakerSlot", cx)
                .child(self.value_box(EditorFocusField::Speaker, window, cx));
            let status = self
                .slot(Some("grid-status"), "statusSlot", cx)
                .child(self.choice_combo(EditorFocusField::Status, window, cx));
            let forced = self.slot(None, "forcedSlot", cx).child(self.check_box(
                EditorFocusField::Forced,
                window,
                cx,
            ));
            let sound = self.slot(None, "soundSlot", cx).child(self.check_box(
                EditorFocusField::Sound,
                window,
                cx,
            ));
            slots.extend([
                (InspectorSlot::Speaker, speaker),
                (InspectorSlot::Status, status),
                (InspectorSlot::Forced, forced),
                (InspectorSlot::Sound, sound),
            ]);
        }
        let max_row = layout.placements.iter().map(|p| p.row).max().unwrap_or(0);
        let row_width = (self.panel_width - 2.0 * COLUMN_MARGIN_X).max(0.0);
        let mut column = div()
            .id("lineInspector")
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.0))
            .child(self.right_drag_listeners(cx));
        for row in 0..=max_row {
            let mut placed: Vec<_> = layout.placements.iter().filter(|p| p.row == row).collect();
            placed.sort_by(|a, b| a.x.total_cmp(&b.x));
            let sizes: Vec<SlotSize> = placed
                .iter()
                .map(|p| self.slot_size(p.slot, wide, window, cx))
                .collect();
            let widths = distribute_row(row_width, &sizes);
            let mut line = div()
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .w_full()
                .gap(px(SLOT_SPACING));
            for ((p, width), size) in placed.into_iter().zip(widths).zip(sizes) {
                let Some(pos) = slots.iter().position(|(s, _)| *s == p.slot) else {
                    continue;
                };
                let (_, el) = slots.remove(pos);
                line = line.child(
                    el.flex_grow(0.0)
                        .flex_shrink(1.0)
                        .flex_basis(px(width))
                        .min_w(px(size.minimum)),
                );
            }
            column = column.child(line);
        }
        column
    }
}

fn captured_drag(
    panel: &Entity<EditorPanel>,
    phase: DispatchPhase,
    cx: &App,
) -> Option<DraggedField> {
    (phase == DispatchPhase::Capture)
        .then(|| panel.read(cx).dragged_field())
        .flatten()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SlotSize {
    minimum: f32,
    preferred: f32,
    grows: bool,
    stretch: Option<f32>,
}

/// Shares out a row as Qt's `RowLayout` does (`QGridLayoutRowData::calculateGeometries`).
fn distribute_row(available: f32, sizes: &[SlotSize]) -> Vec<f32> {
    let room = available - sizes.len().saturating_sub(1) as f32 * SLOT_SPACING;
    let minimum: f32 = sizes.iter().map(|s| s.minimum).sum();
    let preferred: f32 = sizes.iter().map(|s| s.preferred).sum();
    if room <= minimum {
        return sizes.iter().map(|s| s.minimum).collect();
    }
    let widths = if room < preferred {
        let (spare, wanted) = (room - minimum, preferred - minimum);
        grow(
            sizes,
            spare,
            |s| s.minimum,
            |s| {
                let own = s.preferred - s.minimum;
                own * (spare / wanted).powf(own / wanted)
            },
        )
    } else {
        let spare = room - preferred;
        let stretches: f32 = sizes.iter().filter_map(|s| s.stretch).sum();
        grow(
            sizes,
            spare,
            |s| s.preferred,
            |s| match s.stretch {
                _ if !s.grows => 0.0,
                None if stretches == 0.0 => s.preferred,
                None => 0.0,
                Some(stretch) if stretch == stretches => 1.0,
                Some(stretch) => stretch_factor(s.preferred, preferred, stretch, stretches, spare),
            },
        )
    };
    on_whole_pixels(&widths)
}

fn grow(
    sizes: &[SlotSize],
    spare: f32,
    base: impl Fn(&SlotSize) -> f32,
    factor: impl Fn(&SlotSize) -> f32,
) -> Vec<f32> {
    let factors: Vec<f32> = sizes.iter().map(factor).collect();
    let sum: f32 = factors.iter().sum();
    sizes
        .iter()
        .zip(factors)
        .map(|(s, f)| base(s) + if sum > 0.0 { spare * f / sum } else { 0.0 })
        .collect()
}

fn stretch_factor(own: f32, all: f32, stretch: f32, stretches: f32, spare: f32) -> f32 {
    let lacking = (stretch * all - stretches * own) / (stretches - stretch);
    let (own_target, all_target) = if lacking >= 0.0 {
        (own + lacking, all + lacking)
    } else {
        (own, stretches * own / stretch)
    };
    let (own_target, all_target) = (own_target * 1.5, all_target * 1.5);
    let transition = all_target - all;
    let done = spare.min(transition);
    let settled = stretch * all_target / stretches - own;
    let moving = spare * (own_target - own) / transition;
    (done * settled + (transition - done) * moving) / transition
}

fn on_whole_pixels(widths: &[f32]) -> Vec<f32> {
    let mut end = 0.0_f32;
    widths
        .iter()
        .map(|width| {
            let start = end.round();
            end += width;
            end.round() - start
        })
        .collect()
}

impl EditorPanel {
    fn slot_size(&self, slot: InspectorSlot, wide: bool, window: &Window, cx: &App) -> SlotSize {
        let minimum = self.slot_minimum(slot, window, cx);
        let box_growth = |text: &str, padding: f32, smallest: f32| {
            let content = text_width(window, text, small_size(cx), FontWeight::NORMAL);
            (content.ceil() + padding).max(BOX_WIDTH) - smallest
        };
        let value_growth =
            |text: &str| box_growth(text, BOX_PADDING_X + VALUE_PADDING_X, VALUE_BOX_MINIMUM);
        let (growth, grows, stretch) = match slot {
            InspectorSlot::Start | InspectorSlot::End | InspectorSlot::Duration => {
                (0.0, !wide, None)
            }
            InspectorSlot::Style => (
                box_growth(self.state.style(), BOX_PADDING_X, STYLE_MINIMUM),
                true,
                Some(4.0),
            ),
            InspectorSlot::Actor => (value_growth(self.state.actor()), true, Some(3.0)),
            InspectorSlot::Effect => (value_growth(self.state.effect()), true, Some(3.0)),
            InspectorSlot::Layer => (LAYER_WIDTH - LAYER_MINIMUM, false, None),
            InspectorSlot::Margins => (3.0 * (MARGIN_WIDTH - MARGIN_MINIMUM), !wide, None),
            InspectorSlot::Comment | InspectorSlot::Forced | InspectorSlot::Sound => {
                (0.0, false, None)
            }
            InspectorSlot::Speaker => (value_growth(&self.speaker_edit_text), true, Some(3.0)),
            InspectorSlot::Status => (0.0, true, Some(3.0)),
        };
        SlotSize {
            minimum,
            preferred: minimum + growth,
            grows,
            stretch,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SlotSize, distribute_row};
    use crate::fields::{InspectorHeights, InspectorLayout, InspectorSlot, InspectorStep};

    fn slot(minimum: f32, preferred: f32, grows: bool, stretch: Option<f32>) -> SlotSize {
        SlotSize {
            minimum,
            preferred,
            grows,
            stretch,
        }
    }

    #[test]
    fn inspector_rows_share_the_room_like_qt_layouts() {
        let times = [
            slot(103.0, 103.0, true, None),
            slot(97.0, 97.0, true, None),
            slot(130.0, 130.0, true, None),
        ];
        let choices = [
            slot(141.0, 177.0, true, Some(4.0)),
            slot(78.0, 154.0, true, Some(3.0)),
        ];
        let numbers = [
            slot(76.0, 86.0, false, None),
            slot(79.0, 155.0, true, Some(3.0)),
            slot(77.0, 77.0, false, None),
            slot(186.0, 222.0, true, None),
        ];
        assert_eq!(distribute_row(200.0, &times), vec![103.0, 97.0, 130.0]);
        assert_eq!(distribute_row(514.0, &choices), vec![288.0, 220.0]);
        assert_eq!(
            distribute_row(514.0, &numbers),
            vec![84.0, 124.0, 77.0, 211.0]
        );
        assert_eq!(
            distribute_row(618.0, &numbers),
            vec![86.0, 215.0, 77.0, 222.0]
        );
    }

    #[test]
    fn rows_are_as_tall_as_the_program_font_makes_their_tallest_box() {
        let heights = InspectorHeights {
            text_field: 30.0,
            value_box: 26.0,
        };
        let layout =
            InspectorLayout::compute_with(560.0, heights, false, InspectorSlot::smallest_width);
        let top = |slot| layout.placement(slot).expect("a place").y;
        assert_eq!(layout.step, InspectorStep::Medium);
        assert_eq!(
            [
                top(InspectorSlot::Start),
                top(InspectorSlot::Style),
                top(InspectorSlot::Layer),
                layout.height
            ],
            [0.0, 36.0, 68.0, 98.0]
        );
    }
}
