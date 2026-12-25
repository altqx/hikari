use gpui::{App, Div, SharedString, div, prelude::*, px};
use hikari_shell::LocaleDirectionExt as _;
use hikari_visual_tools::{Family, family_info};

use crate::dialogs::VisualToolGuideState;
use crate::rail::bound_keys;
use crate::views::translate;
use crate::widgets::Palette;

fn guide_keys(family: Family, tool_key: &str, cx: &App) -> Vec<(String, String)> {
    let t = |id: &'static str| translate(cx, id).to_string();
    let mut out = Vec::new();
    if !tool_key.is_empty() {
        out.push((tool_key.to_owned(), t("visual-tools-chooses-this-tool")));
    }
    if matches!(
        family,
        Family::Position
            | Family::Move
            | Family::Scale
            | Family::RectangleClip
            | Family::VectorClip
            | Family::Drawing
            | Family::PositionShifter
            | Family::Perspective
    ) {
        let what = match family {
            Family::Scale => t("visual-tools-change-the-scale-by-1"),
            Family::VectorClip | Family::Drawing => t("visual-tools-move-the-selected-points-by"),
            _ => t("visual-tools-nudge-by-one-pixel"),
        };
        out.push((t("visual-tools-arrow-keys"), what));
        if family != Family::Scale {
            out.push((
                t("visual-tools-shift-arrow-keys"),
                t("visual-tools-nudge-by-a-tenth-of"),
            ));
        }
    }
    if family == Family::Move {
        out.push((
            t("visual-tools-alt-arrow-keys"),
            t("visual-tools-nudge-the-end-point"),
        ));
    }
    if matches!(family, Family::VectorClip | Family::Drawing) {
        out.push((
            t("visual-tools-wheel"),
            t("visual-tools-steps-through-the-modes"),
        ));
    }
    if family == Family::Hydra {
        out.push((t("visual-tools-wheel"), t("visual-tools-changes-the-value")));
    }
    if matches!(family, Family::Gradient | Family::TextOnPath) {
        out.push((t("visual-tools-key-enter"), t("visual-tools-applies")));
        out.push((
            t("visual-tools-key-esc"),
            t("visual-tools-drops-the-preview"),
        ));
    }
    out
}

/// Body of the qt-final `VisualToolGuide` popover: what the tool writes, how to use it, and its keys.
pub(crate) fn render_guide(family: Family, cx: &App) -> Div {
    let p = Palette::of(cx);
    let state = VisualToolGuideState::for_family(family, cx);
    let mut body = div()
        .w(px(300.0))
        .text_align_for(p.dir)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .mb(px(4.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(SharedString::from(state.title.clone())),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(p.muted)
                .child(translate(cx, "visual-tools-writes")),
        );
    if let Some(code) = state.writes_tags {
        body = body.child(
            div()
                .w_full()
                .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                .child(code),
        );
    }
    if let Some(note) = state.writes_note.clone() {
        body = body.child(div().w_full().child(SharedString::from(note)));
    }
    let mut lines = div().mt(px(4.0)).flex().flex_col().gap(px(4.0));
    for line in &state.bullets {
        lines = lines.child(
            div()
                .flex()
                .flex_row_for(p.dir)
                .child(
                    div()
                        .w(px(12.0))
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child("•"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(line.clone())),
                ),
        );
    }
    body = body.child(lines);
    let key = bound_keys(family_info(family).hotkey, cx);
    let mut keys = div().mt(px(4.0)).flex().flex_col().gap(px(4.0));
    for (k, text) in guide_keys(family, &key, cx) {
        keys = keys.child(
            div()
                .flex()
                .flex_row_for(p.dir)
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(110.0))
                        .flex_shrink_0()
                        .text_color(p.muted)
                        .child(SharedString::from(k)),
                )
                .child(div().flex_1().min_w_0().child(SharedString::from(text))),
        );
    }
    body = body.child(keys);
    let accent = p.accent;
    body.child(
        div()
            .id("visual-tool-guide-more")
            .mt(px(4.0))
            .text_color(accent)
            .cursor_pointer()
            .child(translate(cx, "visual-tools-more-in-the-guide"))
            .on_click(move |_, _, cx| {
                VisualToolGuideState::for_family(family, cx).open_online_guide(cx);
            }),
    )
}
