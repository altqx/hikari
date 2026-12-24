use std::rc::Rc;

use gpui::{
    App, Context, Div, FocusHandle, FontWeight, Stateful, Window, div, point, prelude::*, px,
    relative,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::controls::body_text;
use hikari_shell::{LocaleDirectionExt as _, type_role_size};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{Family, ToolOption, ToolValue};

use super::{Item, Popup, VisualSubBar, ordered_segments, popover, tag_popup};
use crate::chrome::handle_names;
use crate::fullscreen_typesetting::{SegmentChoice, Segmented, segmented, translate_args};
use crate::guide::render_guide;
use crate::views::{family_short_ftl, group_label_text, translate, translate_count};
use crate::widgets::{Palette, bounds_probe, icon, tip_builder, tool_button};

pub(super) struct Inputs {
    pub family: Family,
    pub options: Vec<ToolOption>,
    pub values: Vec<ToolValue>,
    pub enabled: bool,
    pub batch_count: usize,
    pub target_count: usize,
    pub hint: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Square,
    Circle,
    Cross,
    Line,
    Arrow,
    Outline,
}

fn handle_marks(family: Family) -> &'static [Mark] {
    use Mark::{Arrow, Circle, Cross, Line, Outline, Square};
    match family {
        Family::Position => &[Square, Square],
        Family::Move => &[Square, Circle, Arrow, Cross, Square, Circle, Square],
        Family::Scale => &[Arrow, Arrow, Arrow, Outline, Outline],
        Family::RotationZ => &[Cross, Line, Square, Square],
        Family::RotationXY => &[Cross, Outline],
        Family::RectangleClip => &[Outline],
        Family::VectorClip | Family::TextOnPath => &[Square, Circle],
        Family::Drawing => &[Square, Circle, Outline],
        Family::PositionShifter | Family::Perspective => &[Square, Circle, Cross, Outline, Outline],
        Family::Hydra => &[Outline, Square, Line],
        Family::Gradient => &[Square, Square, Square],
        Family::Crosshair => &[],
    }
}

const fn mark_ftl(mark: Mark) -> &'static str {
    match mark {
        Mark::Square => "visual-tools-square-cf0c5e13",
        Mark::Circle => "visual-tools-circle",
        Mark::Cross => "visual-tools-cross",
        Mark::Line => "visual-tools-line",
        Mark::Arrow => "visual-tools-arrow",
        Mark::Outline => "visual-tools-outline",
    }
}

fn mark_glyph(mark: Mark, p: &Palette) -> Div {
    let slot = div()
        .relative()
        .w(px(12.0))
        .h(px(12.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    match mark {
        Mark::Square | Mark::Circle | Mark::Outline => {
            let side = if mark == Mark::Outline { 12.0 } else { 9.0 };
            let mut shape = div()
                .w(px(side))
                .h(px(side))
                .border_1()
                .border_color(p.danger);
            if mark == Mark::Circle {
                shape = shape.rounded_full();
            }
            if mark != Mark::Outline {
                shape = shape.bg(p.field);
            }
            slot.child(shape)
        }
        Mark::Cross | Mark::Line | Mark::Arrow => {
            let bar = div()
                .absolute()
                .left_0()
                .top(px(5.0))
                .w(px(12.0))
                .h(px(2.0))
                .bg(p.danger);
            let slot = slot.child(bar);
            if mark == Mark::Cross {
                slot.child(
                    div()
                        .absolute()
                        .left(px(5.0))
                        .top_0()
                        .w(px(2.0))
                        .h(px(12.0))
                        .bg(p.danger),
                )
            } else {
                slot
            }
        }
    }
}

fn small_label(text: impl Into<gpui::SharedString>, p: &Palette, cx: &App) -> Div {
    div()
        .text_size(type_role_size(12.0, cx))
        .text_color(p.muted)
        .child(text.into())
}

impl VisualSubBar {
    pub(super) fn target_text(batch_count: usize, target_count: usize, cx: &App) -> String {
        if target_count > 1 || (target_count == 0 && batch_count > 0) {
            translate_count(cx, "visual-tools-changes-lines", target_count)
        } else if batch_count > 0 {
            translate(cx, "visual-tools-changes-1-line").to_string()
        } else {
            translate(cx, "visual-tools-changes-the-active-line").to_string()
        }
    }

    pub(super) fn render_column(
        &mut self,
        input: Inputs,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = Palette::of(cx);
        let Inputs {
            family,
            options,
            values,
            enabled,
            batch_count,
            target_count,
            hint,
        } = input;
        let entity = cx.entity_id();
        let narrow = f32::from(window.viewport_size().width) < 1400.0;

        let dir = p.dir;
        let guide_cell = self.anchor("__inspector_guide");
        let area = self.area.clone();
        let guide_open = matches!(self.popup, Some(Popup::Guide { .. }));
        let guide_text = translate(cx, "visual-tools-how-this-tool-works");
        let mut guide = tool_button(
            "visual-inspector-guide",
            "help",
            24.0,
            guide_open,
            true,
            window,
            cx,
        )
        .relative()
        .a11y_button(guide_text.clone())
        .child(bounds_probe(guide_cell.clone(), None))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.popup = if matches!(this.popup, Some(Popup::Guide { .. })) {
                None
            } else {
                let area = area.get();
                let left = if dir.is_rtl() {
                    area.right() + px(8.0)
                } else {
                    area.left() - px(332.0)
                };
                Some(Popup::Guide {
                    at: point(left, guide_cell.get().origin.y),
                })
            };
            cx.notify();
        }));
        if !guide_open {
            guide = guide.tooltip(tip_builder(guide_text));
        }

        let mut column = div()
            .min_h(relative(1.0))
            .pt(px(3.0))
            .pr(px(4.0))
            .pb(px(3.0))
            .pl(px(6.0))
            .flex()
            .flex_col()
            .text_align_for(dir)
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(translate(cx, family_short_ftl(family))),
                    )
                    .child(guide),
            );

        if !hint.is_empty() {
            let mut fill = p.select;
            fill.a = 0.6;
            let mut boxed = div()
                .w_full()
                .p(px(6.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .flex_row_for(p.dir)
                .gap(px(6.0));
            boxed = if p.high_contrast {
                boxed.border_1().border_color(p.line)
            } else {
                boxed.bg(fill)
            };
            column = column.child(
                boxed
                    .child(div().flex_shrink_0().children(icon(
                        "notice-info",
                        16.0,
                        p.roles.text(),
                        window,
                        cx,
                    )))
                    .child(div().flex_1().min_w_0().child(hint.clone())),
            );
        }

        let segments = if family == Family::Crosshair {
            Vec::new()
        } else {
            ordered_segments(&options, &values)
        };
        for seg in &segments {
            let mut field = div().w_full().flex().flex_col().gap(px(4.0));
            if !seg.group.is_empty() {
                field = field.child(small_label(group_label_text(&seg.group, cx), &p, cx));
            }
            let mut flow = div()
                .w_full()
                .flex()
                .flex_row_for(p.dir)
                .flex_wrap()
                .items_center()
                .gap(px(4.0));
            for item in &seg.items {
                flow = flow.child(match item {
                    Item::Opt(o) => self.render_option(o, true, enabled, window, cx),
                    Item::Val { value, mark_room } => {
                        self.render_value(value, *mark_room, true, enabled, window, cx)
                    }
                });
            }
            column = column.child(field.child(flow));
        }

        let rows = self.tools.read(cx).handle_rows();
        let names = handle_names(family);
        let marks = handle_marks(family);
        let shown: Vec<usize> = (0..names.len().min(marks.len()))
            .filter(|row| rows.contains(&(*row as i32)))
            .collect();
        if !shown.is_empty() {
            let mut list = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(small_label(
                    translate(cx, "visual-tools-on-the-frame"),
                    &p,
                    cx,
                ));
            for row in shown {
                let text = translate_args(
                    cx,
                    "visual-tools-text-ea631c85",
                    &[
                        translate(cx, names[row]).to_string().as_str(),
                        translate(cx, mark_ftl(marks[row])).to_string().as_str(),
                    ],
                );
                list = list.child(
                    div()
                        .flex()
                        .flex_row_for(p.dir)
                        .items_center()
                        .gap(px(8.0))
                        .child(mark_glyph(marks[row], &p))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(text),
                        ),
                );
            }
            column = column.child(list);
        }

        column = column.child(div().flex_1().mt(px(-12.0)));

        if family != Family::Crosshair {
            let picked = translate_args(
                cx,
                "visual-tools-picked-lines-5480c1d5",
                &[batch_count.to_string().as_str()],
            );
            let tools = self.tools.clone();
            let picked = Segmented {
                id: "visual-apply-to",
                choices: vec![
                    SegmentChoice::new(translate(cx, "visual-tools-this-line")),
                    SegmentChoice::new(picked)
                        .tip(translate(cx, "visual-tools-picks-the-selected-lines-the")),
                ],
                current: usize::from(batch_count > 0),
                enabled,
                fill: true,
                height: ThemeMetrics::CONTROL_HEIGHT,
            };
            let mut apply = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(small_label(translate(cx, "visual-tools-apply-to"), &p, cx))
                .child(segmented(
                    picked,
                    Rc::new(move |index: usize, _: &mut Window, cx: &mut App| {
                        tools.update(cx, |c, cx| {
                            if index == 1 {
                                c.pick_selected(cx);
                            } else {
                                c.clear_picked_lines(cx);
                            }
                        });
                    }),
                    window,
                ));
            if family == Family::Hydra {
                apply = apply.child(div().text_color(p.muted).child(Self::target_text(
                    batch_count,
                    target_count,
                    cx,
                )));
            }
            column = column.child(apply);
        }

        let mut root = div()
            .id("visual-inspector")
            .key_context("VisualToolBar")
            .track_focus(focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .w(px(if narrow { 288.0 } else { 320.0 }))
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(body_text(cx))
            .child(bounds_probe(self.area.clone(), Some(entity)))
            .child(column);

        root = root.child(self.scrub_tracker(cx));
        match self.popup.clone() {
            Some(Popup::Choice { name, at }) => {
                if let Some(opt) = options.iter().find(|o| o.name == name) {
                    root = root.child(self.render_choice_menu(opt, at, window, cx));
                }
            }
            Some(Popup::Tags { at, picker, .. }) => root = root.child(tag_popup(at, picker)),
            Some(Popup::Guide { at }) => {
                let body = render_guide(family, cx);
                root = root.child(popover(at, "visual-inspector-guide-popover", body, cx));
            }
            None => {}
        }
        root
    }
}
