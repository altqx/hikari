use gpui::{
    AnyElement, App, FontWeight, HighlightStyle, SharedString, StyledText, Window, accesskit, div,
    prelude::*, px,
};
use hikari_shell::controls::{ControlColours, icon_element, rgba};
use hikari_shell::{LocaleDirectionExt as _, program_direction};

use crate::template_state::TemplateEditor;

/// The badge over the video while it shows the template editor's preview, for 8 px in from the
/// picture's top-left corner. Node effects' badge goes before it.
pub fn video_template_badge(window: &Window, cx: &App) -> Option<AnyElement> {
    let editor = TemplateEditor::try_of(window, cx)?;
    let editor = editor.read(cx);
    let kept = editor.controller().preview_kept();
    if editor.makes_lines_live() && !kept {
        return None;
    }
    let number = editor.source_number(cx);
    let text = (editor.controller()).video_badge_text(number, editor.session(cx)?)?;
    let c = ControlColours::active(cx);
    let (icon, ink) = if kept {
        ("problem", c.warning)
    } else {
        ("template-editor", c.text)
    };
    let title = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let title_end = text.find(" · ").unwrap_or(0);
    let text = SharedString::from(text);
    Some(
        div()
            .id("video-template-badge")
            .role(accesskit::Role::Label)
            .aria_label(text.clone())
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .px(px(5.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .bg(rgba(c.panel))
            .border_1()
            .border_color(rgba(if kept { c.warning } else { c.line }))
            .text_color(rgba(c.text))
            .whitespace_nowrap()
            .children(icon_element(icon, 16.0, ink, false, window, cx))
            .child(StyledText::new(text).with_highlights([(0..title_end, title)]))
            .into_any_element(),
    )
}
