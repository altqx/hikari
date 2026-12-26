use gpui::KeyDownEvent;
use gpui::accesskit::Role;
use hikari_shell::controls::Popover;

use super::*;

const LIST_WIDTH: f32 = 200.0;
const ROW_HEIGHT: f32 = 28.0;
const ROW_INSET: f32 = 6.0;

impl EditorPanel {
    pub(super) fn render_fix_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let suggestions = self.fix_suggestions.as_ref()?;
        let roles = active_theme(cx).roles;
        let title = self.tr("spelling-fix-suggestions", cx);
        let hover = colour_to_rgba(roles.hover());
        let rows = suggestions
            .rows
            .iter()
            .enumerate()
            .map(|(index, word)| {
                let current = index == suggestions.current;
                div()
                    .id(("fixSuggestion", index))
                    .role(Role::ListBoxOption)
                    .aria_label(word.clone())
                    .aria_selected(current)
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(ROW_HEIGHT))
                    .px(px(ROW_INSET))
                    .cursor_pointer()
                    .when(current, |row| {
                        row.aria_active_descendant()
                            .bg(colour_to_rgba(roles.accent()))
                            .text_color(colour_to_rgba(roles.on_accent()))
                    })
                    .when(!current, |row| row.hover(move |s| s.bg(hover)))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .truncate()
                            .child(SharedString::from(word.clone())),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.take_fix_suggestion(index, window, cx);
                    }))
            })
            .collect::<Vec<_>>();
        let list = div()
            .id("fixSuggestionsList")
            .role(Role::ListBox)
            .aria_label(title.clone())
            .track_focus(&self.fix_suggestions_focus)
            .w(px(LIST_WIDTH))
            .max_h(px(ROW_HEIGHT * 8.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(rows)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let Some(open) = this.fix_suggestions.as_mut() else {
                    return;
                };
                match event.keystroke.key.as_str() {
                    "down" => {
                        open.current = (open.current + 1).min(open.rows.len().saturating_sub(1));
                    }
                    "up" => open.current = open.current.saturating_sub(1),
                    "enter" => {
                        let current = open.current;
                        this.take_fix_suggestion(current, window, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let close = |weak: WeakEntity<Self>| {
            move |_: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| {
                    this.fix_suggestions = None;
                    cx.notify();
                });
            }
        };
        let weak = cx.entity().downgrade();
        Some(
            Popover::new("fixSuggestions", suggestions.anchor, title)
                .padding(4.0)
                .initial_focus(&self.fix_suggestions_focus)
                .on_keep(close(weak.clone()))
                .on_revert(close(weak))
                .child(list)
                .into_any_element(),
        )
    }
}
