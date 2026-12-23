use super::*;

impl EditorPanel {
    pub(in crate::panel) fn render_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = active_theme(cx);
        let editable = self.state.editable() && self.state.has_line();
        let strip_width = (self.panel_width - 2.0 * COLUMN_MARGIN_X).max(0.0);
        let (shown, active) = self.shown_groups(strip_width, window, cx);
        let folded = |g: usize| active[g] && g >= shown;
        let any_folded = (0..4).any(folded);
        self.folded_groups = [folded(0), folded(1), folded(2), folded(3)];
        if !any_folded {
            self.folded_menu_open = false;
        }

        let mut strip = div()
            .id("tagStrip")
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .h(px(TOOL))
            .gap(px(STRIP_SPACING))
            .w_full();

        for (tag, role, key, action) in FORMAT_TAGS {
            let name = self.tr(key, cx);
            let tip = self.mapped_tip(&name, action, cx);
            strip = strip.child(
                tool_button(
                    ("tag", tag as usize),
                    role,
                    name,
                    tip,
                    ToolState {
                        enabled: editable,
                        checked: false,
                    },
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.toggle_format_tag(tag, Some(window), cx);
                })),
            );
        }

        if active[0] && shown > 0 {
            let font_name = self.tr("editor-choose-font", cx);
            let font_tip = self.mapped_tip(&font_name, "EDITBOX_CHANGE_FONT", cx);
            strip = strip.child(rule(&theme)).child(
                tool_button(
                    "changeFont",
                    "tag-font",
                    font_name,
                    font_tip,
                    ToolState {
                        enabled: editable,
                        checked: false,
                    },
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.choose_font(window, cx);
                })),
            );
            for slot in 1..=4usize {
                let name = self.tr(COLOUR_KEYS[slot - 1], cx);
                let tip = self.mapped_tip(&name, COLOUR_ACTIONS[slot - 1], cx);
                let anchor = self.anchors.colours[slot - 1].clone();
                strip = strip.child(
                    tool_button(
                        ("changeColour", slot),
                        COLOUR_ICONS[slot - 1],
                        name,
                        tip,
                        ToolState {
                            enabled: editable,
                            checked: false,
                        },
                        window,
                        cx,
                    )
                    .child(record_bounds(&anchor))
                    .when(editable, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_colour_dialog_with_click(slot as i32, false, cx);
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                this.open_colour_dialog_with_click(slot as i32, true, cx);
                            }),
                        )
                    }),
                );
            }
        }

        if active[1] && shown > 1 {
            strip = strip.child(rule(&theme));
            for (id, role, key, action) in [
                (
                    "pasteAllToTranslation",
                    "paste-translation",
                    "editor-paste-all",
                    "EDITBOX_PASTE_ALL_TO_TRANSLATION",
                ),
                (
                    "pasteSelectionToTranslation",
                    "paste-selection-translation",
                    "editor-paste-the-selected-text",
                    "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
                ),
                (
                    "commentOutOriginal",
                    "comment-original",
                    "editor-comment-out-original",
                    "EDITBOX_HIDE_ORIGINAL",
                ),
            ] {
                let name = self.tr(key, cx);
                let tip = self.mapped_tip(&name, action, cx);
                strip = strip.child(
                    tool_button(
                        id,
                        role,
                        name,
                        tip,
                        ToolState {
                            enabled: editable,
                            checked: false,
                        },
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.run_translation_tool(id, window, cx);
                        },
                    )),
                );
            }
            strip = strip.child(rule(&theme));
            let unconfirmed = self.tr("translation-unconfirmed", cx);
            let unconfirmed_tip = self.tr("translation-unconfirmed-marks-the-selected-lines", cx);
            strip = strip.child(
                tool_button(
                    "notConfirmed",
                    "unconfirmed",
                    unconfirmed,
                    unconfirmed_tip,
                    ToolState {
                        enabled: editable,
                        checked: self.state.unconfirmed(),
                    },
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_unconfirmed(cx);
                })),
            );
            let moving = self.tr("translation-tags-from-original", cx);
            let moving_tip = self.tr("translation-tags-from-original-the-translation", cx);
            strip = strip.child(
                tool_button(
                    "movingTags",
                    "moving-tags",
                    moving,
                    moving_tip,
                    ToolState {
                        enabled: true,
                        checked: self.state.move_tags(),
                    },
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let next = !this.state.move_tags();
                    this.set_move_tags(next, Some(window), cx);
                })),
            );
        }

        if active[2] && shown > 2 {
            strip = strip
                .child(rule(&theme))
                .child(self.render_alignment(window, cx));
        }

        if active[3] && shown > 3 {
            strip = strip.child(rule(&theme));
            for idx in visual_button_indices(self.tag_buttons.count(), false) {
                let Some(button) = self.tag_buttons.button(idx) else {
                    continue;
                };
                let name = SharedString::from(
                    crate::tag_buttons::tag_button_accessible_name(button).to_owned(),
                );
                let tip_text = if !button.name.is_empty() && !button.icon.is_empty() {
                    format!("{}: {}", button.name, button.tag)
                } else {
                    button.tag.clone()
                };
                let tip = self.mapped_tip(&tip_text, &format!("EDITBOX_TAG_BUTTON{}", idx + 1), cx);
                let content: AnyElement = if button.icon.is_empty() {
                    div()
                        .text_color(colour_to_rgba(if editable {
                            theme.roles.text()
                        } else {
                            theme.roles.disabled()
                        }))
                        .child(SharedString::from(tag_button_text(button).to_owned()))
                        .into_any_element()
                } else {
                    icon(&button.icon, 16.0, editable, window, cx)
                };
                let tags = self.anchors.tags.clone();
                let el = tool_frame(("tagButton", idx), &theme, editable, false, false)
                    .px(px(TAG_BUTTON_PADDING))
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                let mut all = tags.take();
                                if all.len() <= idx {
                                    all.resize(idx + 1, bounds);
                                }
                                all[idx] = bounds;
                                tags.set(all);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .a11y_button(name)
                    .child(content)
                    .when(editable, |el| {
                        el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.trigger_tag_button(idx, Some(window), cx);
                        }))
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            let anchor = this.anchors.tags.take().get(idx).copied();
                            this.open_edit_tag_button_popover(idx, anchor, window, cx);
                        }),
                    );
                strip = strip.child(with_tip(el, tip));
            }
            if !self.tag_buttons.is_full() {
                let add = self.tr("editor-add-a-tag-button", cx);
                strip = strip.child(
                    tool_button(
                        "addTagButton",
                        "add",
                        add.clone(),
                        add,
                        ToolState {
                            enabled: true,
                            checked: false,
                        },
                        window,
                        cx,
                    )
                    .child(record_bounds(&self.anchors.add))
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            let anchor = this.anchors.add.get();
                            this.open_add_tag_button_popover(anchor, window, cx);
                        },
                    )),
                );
            }
        }

        if any_folded {
            let more = self.tr("workspace-more-options", cx);
            let anchor = self.anchors.more.clone();
            strip = strip.child(
                div()
                    .relative()
                    .flex_none()
                    .child(
                        tool_button(
                            "tagStripMore",
                            "menu-more",
                            more.clone(),
                            more,
                            ToolState {
                                enabled: true,
                                checked: self.folded_menu_open,
                            },
                            window,
                            cx,
                        )
                        .child(record_bounds(&anchor))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.folded_menu_open = !this.folded_menu_open;
                                cx.notify();
                            },
                        )),
                    )
                    .when(self.folded_menu_open, |el| {
                        el.child(self.render_more_menu(window, cx))
                    }),
            );
        }

        strip
            .child(div().flex_grow(1.0).min_w(px(STRIP_GAP)))
            .child(self.render_counters(window, cx))
            .children(self.has_ai_actions(cx).then(|| {
                let name = self.tr("inline-ai-ai-actions", cx);
                let state = ToolState {
                    enabled: true,
                    checked: false,
                };
                tool_button(
                    "tagStripAi",
                    "ai-assistant",
                    name.clone(),
                    name,
                    state,
                    window,
                    cx,
                )
                .child(record_bounds(&self.anchors.ai))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_ai_menu(window, cx);
                }))
            }))
    }

    fn run_translation_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "pasteAllToTranslation" => {
                self.paste_all_to_translation(cx);
            }
            "pasteSelectionToTranslation" => {
                self.paste_selection_to_translation(Some(window), cx);
            }
            _ => {
                self.comment_out_original(cx);
            }
        }
    }

    fn choose_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let role = self.active_role;
        let (start, end) = {
            let r = self.input_for(role).read(cx).selected_range_utf16();
            (r.start, r.end)
        };
        let args = serde_json::json!({
            "start": start,
            "end": end,
            "tagsHidden": !self.state.show_tags(),
        });
        cx.defer_in(window, move |_, window, cx| {
            let _ = hikari_shell::CommandRegistry::dispatch_global(
                "EDITBOX_CHANGE_FONT",
                &args,
                Some(window),
                cx,
            );
        });
    }

    fn render_counters(&self, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let i18n = self.i18n.read(cx);
        let limits = self.state.reading_limits();
        let mut row = div()
            .id("lineCounters")
            .flex()
            .flex_row_for(self.layout_dir)
            .flex_none()
            .items_center()
            .gap(px(COUNTER_SPACING));
        let wraps_tip = {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", limits.line_length);
            args.set("count", limits.max_lines);
            i18n.runtime()
                .format("editor-number-of-characters-in-each", &args)
        };
        let cps_tip = {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", limits.cps_warning);
            i18n.runtime()
                .format("editor-characters-per-second-keep-it", &args)
        };
        for (id, name, text, warning, error, tip) in [
            (
                "charsCounter",
                i18n.get("grid-wraps").into_owned(),
                self.state.chars_text(),
                self.state.chars_warning(),
                false,
                wraps_tip,
            ),
            (
                "cpsCounter",
                i18n.get("grid-cps").into_owned(),
                self.state.cps_text(),
                self.state.cps_warning() || self.state.cps_error(),
                self.state.cps_error(),
                cps_tip,
            ),
        ] {
            if text.is_empty() {
                continue;
            }
            let split = text.rfind('/').unwrap_or(text.len());
            let tone = if error {
                roles.danger()
            } else {
                roles.warning()
            };
            let value = SharedString::from(text[..split].to_owned());
            let limit = SharedString::from(text[split..].to_owned());
            let a11y = SharedString::from(format!("{name} {text}"));
            let counter = div()
                .id(id)
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .gap(px(4.0))
                .a11y_static_text(a11y)
                .when(warning, |el| {
                    el.child(
                        IconBridge::try_global(cx)
                            .and_then(|b| {
                                b.icon_element(
                                    "notice-warning",
                                    px(12.0),
                                    tone,
                                    tone,
                                    false,
                                    window,
                                )
                            })
                            .map(|i| i.into_any_element())
                            .unwrap_or_else(|| div().into_any_element()),
                    )
                })
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(self.layout_dir)
                        .child(
                            div()
                                .text_color(colour_to_rgba(if warning {
                                    tone
                                } else {
                                    roles.text()
                                }))
                                .when(warning, |el| el.font_weight(FontWeight::BOLD))
                                .child(value),
                        )
                        .child(div().text_color(colour_to_rgba(roles.muted())).child(limit)),
                );
            row = row.child(with_tip(counter, SharedString::from(tip)));
        }
        row
    }

    fn render_alignment(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let enabled = self.state.editable() && self.state.has_line() && self.state.ass_fields();
        let mixed = self.state.alignment_mixed();
        let current = if mixed || self.state.alignment_index().is_none() {
            0
        } else {
            self.state.alignment()
        };
        let role = alignment_icon_role(current, mixed);
        let label = self.tr("editor-text-position", cx);
        let tip = if self.alignment_popover.open {
            SharedString::default()
        } else {
            SharedString::from(self.alignment_tooltip(cx))
        };
        let open = self.alignment_popover.open;
        let button = tool_frame("alignmentChoice", &theme, enabled, false, open)
            .w(px(TOOL))
            .a11y_button(label)
            .child(icon(&role, 16.0, enabled, window, cx))
            .when(enabled, |el| {
                el.on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if this.alignment_popover.open {
                        this.close_alignment_popover(cx);
                    } else {
                        this.open_alignment_popover(!event.is_keyboard(), cx);
                    }
                }))
                .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                    this.alignment_button_hovered = *hovered;
                    this.schedule_alignment_hover(window, cx);
                }))
            });
        div()
            .relative()
            .flex_none()
            .child(with_tip(button, tip))
            .when(open, |el| el.child(self.render_alignment_grid(window, cx)))
    }

    fn schedule_alignment_hover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opening = !self.alignment_popover.open && self.alignment_button_hovered;
        let closing = self.alignment_popover.open
            && self.alignment_popover.opened_by_hover
            && !self.alignment_button_hovered
            && !self.alignment_grid_hovered;
        if !opening && !closing {
            self.alignment_hover_task = None;
            return;
        }
        let delay = if opening { 400 } else { 300 };
        self.alignment_hover_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(delay))
                .await;
            let _ = this.update(cx, |this, cx| {
                if opening && this.alignment_button_hovered && !this.alignment_popover.open {
                    this.open_alignment_popover(true, cx);
                } else if !opening && !this.alignment_button_hovered && !this.alignment_grid_hovered
                {
                    this.leave_alignment_hover(cx);
                }
            });
        }));
    }

    fn render_alignment_grid(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let i18n = self.i18n.read(cx).runtime();
        let current = if self.state.alignment_mixed() {
            0
        } else {
            self.state.alignment()
        };
        let keyed = !self.alignment_popover.opened_by_hover;
        let mut grid = div().flex().flex_col().gap(px(2.0));
        for row in [[7, 8, 9], [4, 5, 6], [1, 2, 3]] {
            let mut line = div().flex().flex_row_for(self.layout_dir).gap(px(2.0));
            for n in row {
                let name = SharedString::from(crate::fields::alignment_tooltip(i18n, n, false));
                let checked = n == current;
                let ring = keyed && n == self.alignment_popover.highlighted;
                let cell = tool_frame(("alignmentCell", n as usize), &theme, true, checked, false)
                    .w(px(TOOL))
                    .a11y_button(name.clone())
                    .when(ring, |el| {
                        el.border_1().border_color(colour_to_rgba(roles.focus()))
                    })
                    .child(icon(&format!("alignment-{n}"), 16.0, true, window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.click_alignment_cell(n, Some(window), cx);
                    }));
                line = line.child(with_tip(cell, name));
            }
            grid = grid.child(line);
        }
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("alignmentGrid")
                    .ml(px((TOOL - (3.0 * TOOL + 2.0 * 2.0 + 2.0 * 4.0 + 2.0)) / 2.0))
                    .p(px(4.0))
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .shadow_md()
                    .occlude()
                    .child(hikari_shell::covers_web_views())
                    .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                        this.alignment_grid_hovered = *hovered;
                        this.schedule_alignment_hover(window, cx);
                    }))
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        if !this.alignment_button_hovered {
                            this.close_alignment_popover(cx);
                        }
                    }))
                    .child(grid),
            ),
        )
        .with_priority(1)
    }

    fn render_more_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let editable = self.state.editable() && self.state.has_line();
        let [look, translation, align, custom] = self.folded_groups;
        let mut menu = div().flex().flex_col().py(px(4.0)).min_w(px(220.0));
        let item = |id: ElementId,
                    role: &str,
                    text: SharedString,
                    keys: Option<String>,
                    enabled: bool,
                    checked: bool,
                    window: &Window,
                    cx: &App| {
            div()
                .id(id)
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(8.0))
                .flex()
                .flex_row_for(self.layout_dir)
                .items_center()
                .gap(px(8.0))
                .when(checked, |el| el.bg(colour_to_rgba(roles.select())))
                .when(enabled, |el| {
                    el.hover(|s| s.bg(colour_to_rgba(roles.hover())))
                })
                .text_color(colour_to_rgba(if enabled {
                    roles.text()
                } else {
                    roles.disabled()
                }))
                .a11y_menu_item(
                    text.clone(),
                    keys.clone().map(SharedString::from),
                    checked.then_some(true),
                    !enabled,
                )
                .child(icon(role, 16.0, enabled, window, cx))
                .child(div().flex_grow(1.0).child(text))
                .children(keys.map(|k| {
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(k))
                }))
        };
        let separator = || {
            div()
                .my(px(4.0))
                .h(px(1.0))
                .bg(colour_to_rgba(roles.line()))
        };
        let keys = |action: &str| shortcut_text(action, cx);
        if look {
            menu = menu.child(
                item(
                    "foldedFont".into(),
                    "tag-font",
                    self.tr("editor-choose-font", cx),
                    keys("EDITBOX_CHANGE_FONT"),
                    editable,
                    false,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.folded_menu_open = false;
                    this.choose_font(window, cx);
                })),
            );
            for slot in 1..=4usize {
                menu = menu.child(
                    item(
                        ("foldedColour", slot).into(),
                        COLOUR_ICONS[slot - 1],
                        self.tr(COLOUR_KEYS[slot - 1], cx),
                        keys(COLOUR_ACTIONS[slot - 1]),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.folded_menu_open = false;
                            this.open_colour_dialog_with_click(slot as i32, false, cx);
                        },
                    )),
                );
            }
            if translation || align || custom {
                menu = menu.child(separator());
            }
        }
        if translation {
            for (id, role, key, action) in [
                (
                    "pasteAllToTranslation",
                    "paste-translation",
                    "editor-paste-all",
                    "EDITBOX_PASTE_ALL_TO_TRANSLATION",
                ),
                (
                    "pasteSelectionToTranslation",
                    "paste-selection-translation",
                    "editor-paste-the-selected-text",
                    "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
                ),
                (
                    "commentOutOriginal",
                    "comment-original",
                    "editor-comment-out-original",
                    "EDITBOX_HIDE_ORIGINAL",
                ),
            ] {
                menu = menu.child(
                    item(
                        id.into(),
                        role,
                        self.tr(key, cx),
                        keys(action),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            this.run_translation_tool(id, window, cx);
                        },
                    )),
                );
            }
            menu = menu
                .child(
                    item(
                        "foldedNotConfirmed".into(),
                        "unconfirmed",
                        self.tr("translation-unconfirmed", cx),
                        None,
                        editable,
                        self.state.unconfirmed(),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.folded_menu_open = false;
                        this.toggle_unconfirmed(cx);
                    })),
                )
                .child(
                    item(
                        "foldedMovingTags".into(),
                        "moving-tags",
                        self.tr("translation-tags-from-original", cx),
                        None,
                        true,
                        self.state.move_tags(),
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            let next = !this.state.move_tags();
                            this.set_move_tags(next, Some(window), cx);
                        },
                    )),
                );
            if align || custom {
                menu = menu.child(separator());
            }
        }
        if align {
            let enabled = editable && self.state.ass_fields();
            let current = if self.state.alignment_mixed() {
                0
            } else {
                self.state.alignment()
            };
            let i18n = self.i18n.read(cx).runtime();
            for n in [7, 8, 9, 4, 5, 6, 1, 2, 3] {
                let name = SharedString::from(crate::fields::alignment_tooltip(i18n, n, false));
                menu = menu.child(
                    item(
                        ("foldedAlignment", n as usize).into(),
                        &format!("alignment-{n}"),
                        name,
                        None,
                        enabled,
                        n == current,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            this.click_alignment_cell(n, Some(window), cx);
                        },
                    )),
                );
            }
            if custom {
                menu = menu.child(separator());
            }
        }
        if custom {
            for idx in 0..self.tag_buttons.count() {
                let Some(button) = self.tag_buttons.button(idx) else {
                    continue;
                };
                let text = SharedString::from(if button.name.is_empty() {
                    button.tag.clone()
                } else {
                    button.name.clone()
                });
                let role = button.icon.clone();
                menu = menu.child(
                    item(
                        ("foldedTagButton", idx).into(),
                        &role,
                        text,
                        keys(&format!("EDITBOX_TAG_BUTTON{}", idx + 1)),
                        editable,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.trigger_folded_tag_button(idx, Some(window), cx);
                        },
                    )),
                );
            }
            if !self.tag_buttons.is_full() {
                menu = menu.child(
                    item(
                        "foldedAddTagButton".into(),
                        "add",
                        self.tr("editor-add-a-tag-button", cx),
                        None,
                        true,
                        false,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.folded_menu_open = false;
                            let anchor = this.anchors.more.get();
                            this.open_add_tag_button_popover(anchor, window, cx);
                        },
                    )),
                );
            }
        }
        deferred(
            anchored().snap_to_window().child(
                div()
                    .id("tagStripMoreMenu")
                    .mt(px(TOOL))
                    .rounded(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .shadow_md()
                    .occlude()
                    .child(hikari_shell::covers_web_views())
                    .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.folded_menu_open = false;
                        cx.notify();
                    }))
                    .child(menu),
            ),
        )
        .with_priority(1)
    }
}
