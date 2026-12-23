use std::ops::Range;

use gpui::{HighlightStyle, StrikethroughStyle, StyledText};
use hikari_editor_core::DiffKind;

use super::*;

const INSET: f32 = 6.0;
const ADDED_OPACITY: f32 = 0.22;

impl EditorPanel {
    pub(in crate::panel) fn render_as_it_was(
        &self,
        role: EditorTextRole,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        if !self.state.show_as_it_was() || !self.state.has_line() {
            return None;
        }
        let theme = active_theme(cx);
        let added = HighlightStyle {
            background_color: Some(
                theme
                    .tint_fill(theme.roles.success(), ADDED_OPACITY)
                    .to_hsla(),
            ),
            ..Default::default()
        };
        let removed = HighlightStyle {
            color: Some(theme.roles.danger().to_hsla()),
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.0),
                color: None,
            }),
            ..Default::default()
        };
        let mut text = String::new();
        let mut marks: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for (kind, part) in self.state.as_it_was(role) {
            let start = text.len();
            text.push_str(&part);
            match kind {
                DiffKind::Same => {}
                DiffKind::Added => marks.push((start..text.len(), added)),
                DiffKind::Removed => marks.push((start..text.len(), removed)),
            }
        }
        let id = match role {
            EditorTextRole::Original => "lineTextAsItWas",
            EditorTextRole::Translation => "translationTextAsItWas",
        };
        Some(
            div()
                .id(id)
                .a11y_static_text(self.tr("editor-line-as-it-was", cx))
                .flex_none()
                .px(px(INSET))
                .text_color(colour_to_rgba(theme.roles.muted()))
                .child(StyledText::new(text).with_highlights(marks)),
        )
    }
}
