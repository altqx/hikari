use super::*;

impl EditorPanel {
    pub(in crate::panel) fn colour_anchor(&self, slot: i32) -> Option<Bounds<Pixels>> {
        if self.folded_groups[0] {
            self.anchors.more.get()
        } else {
            self.anchors.colours[slot.clamp(1, 4) as usize - 1].get()
        }
    }

    pub(in crate::panel) fn render_popovers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(list) = self.render_combo_list(cx) {
            out.push(list);
        }
        out.push(self.colour_popover.clone().into_any_element());
        if let Some(caret) = self.tag_list_at
            && self.state.tag_list().popup_shown()
        {
            let roles = active_theme(cx).roles;
            out.push(
                deferred(
                    anchored()
                        .position(point(caret.left(), caret.bottom() + px(5.0)))
                        .snap_to_window_with_margin(px(4.0))
                        .child(
                            div()
                                .id("lineTextTagList")
                                .occlude()
                                .child(hikari_shell::covers_web_views())
                                .p(px(1.0))
                                .bg(colour_to_rgba(roles.panel()))
                                .border_1()
                                .border_color(colour_to_rgba(roles.line()))
                                .child(self.tag_list_popup.clone()),
                        ),
                )
                .with_priority(2)
                .into_any_element(),
            );
        }
        out.push(self.tag_button_popover.clone().into_any_element());
        out
    }
}

impl EditorPanel {
    fn render_combo_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.open_dropdown?;
        let anchor = match field {
            EditorFocusField::StyleChoice => self.anchors.style.get(),
            EditorFocusField::Actor => self.anchors.actor.get(),
            _ => self.anchors.effect.get(),
        }?;
        let items: Vec<SharedString> = self
            .list_items(field)
            .iter()
            .map(|item| SharedString::from(item.clone()))
            .collect();
        let pick = cx.weak_entity();
        let dismiss = cx.weak_entity();
        Some(
            ComboPopupList::new(
                ("editorComboList", field as usize),
                anchor,
                items,
                self.list_current(field),
            )
            .on_select(move |index, _, cx| {
                let _ = pick.update(cx, |this, cx| this.choose_from_list(field, index, cx));
            })
            .on_dismiss(move |window, cx| {
                let _ = dismiss.update(cx, |this, cx| {
                    this.close_dropdown();
                    this.focus_field(field, Some(window), cx);
                    cx.notify();
                });
            })
            .into_any_element(),
        )
    }
}
