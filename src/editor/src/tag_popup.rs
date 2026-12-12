use gpui::{Context, EventEmitter, MouseButton, Render, SharedString, Window, div, prelude::*, px};
use hikari_a11y::ControlA11yExt as _;
use hikari_editor_core::{ActiveHover, TAG_LIST_MAX_VISIBLE, TagListRow};
use hikari_shell::{active_theme, colour_to_rgba};

/// Events emitted by [`TagListPopup`] when the user picks or dismisses a completion item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagListPopupEvent {
    Accept(usize),
    Dismiss,
}

/// Inline completion and hover popup anchored to the edit box caret via [`hikari_shell::InlineOverlayHost`].
pub struct TagListPopup {
    rows: Vec<TagListRow>,
    selected: usize,
    hover: Option<ActiveHover>,
}

impl EventEmitter<TagListPopupEvent> for TagListPopup {}

impl Default for TagListPopup {
    fn default() -> Self {
        Self::new()
    }
}

impl TagListPopup {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            selected: 0,
            hover: None,
        }
    }

    pub fn set_rows(&mut self, rows: Vec<TagListRow>, selected: usize, cx: &mut Context<Self>) {
        self.rows = rows;
        self.selected = selected.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    pub fn set_hover(&mut self, hover: Option<ActiveHover>, cx: &mut Context<Self>) {
        if self.hover != hover {
            self.hover = hover;
            cx.notify();
        }
    }

    pub fn rows(&self) -> &[TagListRow] {
        &self.rows
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn hover(&self) -> Option<&ActiveHover> {
        self.hover.as_ref()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.hover.is_none()
    }
}

fn row_label_and_detail(row: &TagListRow) -> (SharedString, SharedString) {
    match row {
        TagListRow::CoreTag { tag, .. } => (SharedString::from(*tag), SharedString::default()),
        TagListRow::Provider { label, detail, .. } => (
            SharedString::from(label.clone()),
            SharedString::from(detail.clone()),
        ),
    }
}

impl Render for TagListPopup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;

        let mut body = div()
            .id("tag-list-popup")
            .flex()
            .flex_col()
            .p_1()
            .gap(px(2.0));

        for (idx, row) in self.rows.iter().take(TAG_LIST_MAX_VISIBLE).enumerate() {
            let is_selected = idx == self.selected;
            let (label, detail) = row_label_and_detail(row);
            body = body.child(
                div()
                    .id(("tag-list-row", idx))
                    .flex()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(if is_selected {
                        roles.select()
                    } else {
                        roles.raised()
                    }))
                    .a11y_button(label.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.selected = idx;
                            cx.emit(TagListPopupEvent::Accept(idx));
                            cx.notify();
                        }),
                    )
                    .child(div().text_xs().child(label))
                    .when(!detail.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(detail),
                        )
                    }),
            );
        }

        if let Some(hover) = &self.hover {
            body = body.child(
                div()
                    .id("tag-list-hover")
                    .px_2()
                    .py_1()
                    .border_t_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .text_xs()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(SharedString::from(hover.text.clone())),
            );
        }

        body
    }
}
