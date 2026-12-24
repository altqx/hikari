use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, Global, IntoElement, Pixels, Point, Render,
    SharedString, Subscription, Window, anchored, deferred, div, point, prelude::*, px,
};
use hikari_settings::WindowId;
use hikari_shell::controls::body_text;
use hikari_shell::{
    LocaleDirectionExt as _, VideoToolChrome, VideoToolChromeFactory, type_role_size,
};
use hikari_theme::{TypeRole, UiFont};
use hikari_visual_tools::{Family, LastChange, ToolValue};

use crate::bar::VisualSubBar;
use crate::controller::VisualToolsController;
use crate::rail::{SharedHint, VisualToolRail, observe_visual_sources};
use crate::value_fields::{HasValueFields, ShownValue, ValueFields, value_field};
use crate::views::{group_label_text, translate, warning_text};
use crate::widgets::{Palette, tip_builder, tool_button};
use crate::window_tools::visual_tools;

/// The X and Y readout qt-final `VisualPointerReadout` shows in the transport row while the pointer tool is active.
pub struct VisualPointerReadout {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
}

impl Render for VisualPointerReadout {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(&self.tools, cx));
        }
        let p = Palette::of(cx);
        let (family, values) = self
            .tools
            .update(cx, |c, cx| (c.active_family(), c.values(cx)));
        if family != Family::Crosshair {
            return div();
        }
        let value = |name: &str| -> ToolValue {
            values
                .iter()
                .find(|v| v.name == name)
                .cloned()
                .unwrap_or_default()
        };
        let mut row = div().flex().flex_row_for(p.dir).items_center().gap(px(3.0));
        for name in ["x", "y"] {
            let v = value(name);
            let shown = !v.text.is_empty();
            row = row
                .child(
                    div()
                        .text_color(p.muted)
                        .when(!shown, |d| d.invisible())
                        .child(SharedString::from(v.label)),
                )
                .child(
                    div()
                        .min_w(px(44.0))
                        .ms_for(p.dir.flipped(), px(4.0))
                        .flex()
                        .flex_row_for(p.dir)
                        .justify_end()
                        .text_color(p.text)
                        .child(SharedString::from(v.text)),
                );
        }
        row
    }
}

#[derive(Default)]
struct StagePopover(Option<(WindowId, Point<Pixels>, AnyView)>);

impl Global for StagePopover {}

/// Shows `view` as qt-final's `Popover` under the window point `at`, over `shell`'s video stage.
pub fn show_stage_popover(shell: WindowId, at: Point<Pixels>, view: AnyView, cx: &mut App) {
    cx.set_global(StagePopover(Some((shell, at, view))));
}

/// Closes the popover [`show_stage_popover`] opened.
pub fn close_stage_popover(cx: &mut App) {
    cx.set_global(StagePopover(None));
}

/// Stage layer above the video: the qt-final `VisualOverlay` warning label for a line the tool
/// cannot edit here, and the `VisualLastChange` card of the All tags tool.
pub struct VisualStageOverlay {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
    fields: ValueFields,
}

impl VisualStageOverlay {
    fn last_change_card(
        &mut self,
        last: LastChange,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = Palette::of(cx);
        let change = match last.change {
            1 => "visual-tools-add",
            2 => "visual-tools-multiply",
            3 => "visual-tools-gradient",
            _ => "visual-tools-set",
        };
        let lines = if last.lines > 1 {
            crate::views::translate_count(cx, "visual-tools-lines-bd39ba7f", last.lines as usize)
        } else {
            translate(cx, "visual-tools-1-line").to_string()
        };
        let summary = format!("{} · {} · {lines}", last.tag, translate(cx, change));
        let title = translate(cx, "visual-tools-last-change");
        let close_text = translate(cx, "visual-tools-close");
        let mut values = div().flex().flex_row_for(p.dir).flex_wrap().gap(px(8.0));
        for v in &last.values {
            let label = [v.group.as_str(), v.label.as_str()]
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| group_label_text(s, cx))
                .collect::<Vec<_>>()
                .join(" ");
            let mut entry = div().flex().flex_row_for(p.dir).items_center().gap(px(4.0));
            if v.swatch != 0 {
                entry = entry.child(
                    div()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded(px(2.0))
                        .border_1()
                        .border_color(p.control)
                        .bg(crate::paint::argb_to_rgba(v.swatch | 0xff00_0000)),
                );
            }
            let shown = ShownValue {
                name: &v.name,
                text: &v.text,
                label: format!("{title} {}", group_label_text(&v.label, cx)).into(),
                unit: "",
                enabled,
                width: Some(64.0),
            };
            entry = entry
                .child(div().text_color(p.muted).child(SharedString::from(label)))
                .child(value_field(self, shown, window, cx));
            values = values.child(entry);
        }
        div()
            .id("visual-last-change")
            .text_align_for(p.dir)
            .occlude()
            .child(hikari_shell::covers_web_views())
            .absolute()
            .top(px(14.0))
            .end_for(p.dir, px(14.0))
            .min_w(px(268.0))
            .max_w(px(420.0))
            .pt(px(8.0))
            .pb(px(8.0))
            .px(px(10.0))
            .rounded(px(4.0))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .text_color(p.text)
            .text_size(body_text(cx))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(div().font_weight(gpui::FontWeight::BOLD).child(title))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(p.muted)
                            .child(SharedString::from(summary)),
                    )
                    .child(
                        tool_button(
                            "visual-last-change-close",
                            "tab-close",
                            24.0,
                            false,
                            true,
                            window,
                            cx,
                        )
                        .tooltip(tip_builder(close_text))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tools.update(cx, |c, cx| c.dismiss_last_change(cx));
                        })),
                    ),
            )
            .child(values)
            .child(
                div()
                    .text_size(UiFont::current(cx).role_size(TypeRole::pixels_less(
                        1.0,
                        10.0,
                        gpui::FontWeight::NORMAL,
                    )))
                    .text_color(p.muted)
                    .child(translate(cx, "visual-tools-change-a-value-to-redo")),
            )
    }
}

impl HasValueFields for VisualStageOverlay {
    fn value_fields(&mut self) -> &mut ValueFields {
        &mut self.fields
    }

    fn value_entered(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        self.tools
            .update(cx, |tools, cx| tools.edit_last_change(name, text, cx));
    }

    fn escape_without_edit(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        true
    }
}

impl Render for VisualStageOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(&self.tools, cx);
            if let Some(media) = hikari_shell::media_session_in(self.tools.read(cx).shell(), cx) {
                subs.push(cx.observe(&media, |_, _, cx| cx.notify()));
            }
            subs.push(cx.observe_global::<StagePopover>(|_, cx| cx.notify()));
            self.subs = Some(subs);
        }
        let mut root = div().absolute().inset_0();
        let popover = cx.try_global::<StagePopover>().and_then(|s| s.0.clone());
        if let Some((shell, at, view)) = popover
            && shell == self.tools.read(cx).shell()
        {
            root = root.child(
                deferred(
                    anchored()
                        .position(at + point(px(0.0), px(5.0)))
                        .snap_to_window_with_margin(px(8.0))
                        .child(view),
                )
                .with_priority(3),
            );
        }
        let shell = self.tools.read(cx).shell();
        let has_video = hikari_shell::media_session_in(shell, cx)
            .is_some_and(|media| media.read(cx).timeline().video().is_some());
        if !has_video {
            self.fields.drop_edits();
            return root;
        }
        let (family, warning, rect, last, enabled, hovered) = self.tools.update(cx, |c, cx| {
            (
                c.active_family(),
                c.warning(cx),
                c.video_rect_logical(),
                c.last_change(cx),
                c.rail_enabled(cx) && !c.gesture_active(),
                c.hovered_handle(),
            )
        });
        let p = Palette::of(cx);
        if let (Some(text), Some((x, y, w, h))) = (warning_text(warning, cx), rect) {
            let size = (w / 20.0).max(1.0);
            let pad = (size / 3.0).max(2.0);
            let font = UiFont::current(cx);
            root = root.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .p(px(pad))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(p.line)
                            .bg(gpui::Rgba { a: 0.85, ..p.panel })
                            .text_color(p.danger)
                            .text_size(px(size))
                            .line_height(gpui::relative(font.line_height / font.size))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_center()
                            .child(text),
                    ),
            );
        }
        if let Some((row, x, y)) = hovered
            && let Some(id) = usize::try_from(row)
                .ok()
                .and_then(|r| handle_names(family).get(r))
        {
            root = root.child(
                div()
                    .absolute()
                    .left(px(x + 14.0))
                    .top(px(y + 18.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(p.raised)
                    .border_1()
                    .border_color(p.line)
                    .text_color(p.text)
                    .text_size(type_role_size(12.0, cx))
                    .whitespace_nowrap()
                    .child(translate(cx, id)),
            );
        }
        match last {
            Some(last) if family == Family::Hydra && !last.values.is_empty() => {
                root = root.child(self.last_change_card(last, enabled, window, cx));
            }
            _ => self.fields.drop_edits(),
        }
        root
    }
}

pub(crate) fn handle_names(family: Family) -> &'static [&'static str] {
    match family {
        Family::Position => &["visual-tools-position", "visual-tools-helper-cross"],
        Family::Move => &[
            "visual-tools-start-point",
            "visual-tools-end-point",
            "visual-tools-path",
            "visual-tools-current-position",
            "visual-tools-first-point",
            "visual-tools-second-point",
            "visual-tools-helper-cross",
        ],
        Family::Scale => &[
            "visual-tools-width",
            "visual-tools-height",
            "visual-tools-both",
            "visual-tools-target-rectangle",
            "visual-tools-original-rectangle",
        ],
        Family::RotationZ => &[
            "visual-tools-origin",
            "visual-tools-angle",
            "visual-tools-first-point",
            "visual-tools-second-point",
        ],
        Family::RotationXY => &["visual-tools-origin", "visual-tools-tilt-grid"],
        Family::RectangleClip => &["visual-tools-edges-and-corners"],
        Family::VectorClip | Family::TextOnPath => {
            &["visual-tools-point", "visual-tools-curve-handle"]
        }
        Family::Drawing => &[
            "visual-tools-point",
            "visual-tools-curve-handle",
            "visual-tools-shape-rectangle",
        ],
        Family::PositionShifter => &[
            "visual-tools-position-and-move-start",
            "visual-tools-move-end",
            "visual-tools-origin",
            "visual-tools-clip",
            "visual-tools-drawing",
        ],
        Family::Hydra => &[
            "visual-tools-changed-line",
            "visual-tools-slider-knob",
            "visual-tools-slider-track",
        ],
        Family::Perspective => &[
            "visual-tools-corners",
            "visual-tools-plane-corners",
            "visual-tools-origin",
            "visual-tools-text-6ed3d02e",
            "visual-tools-plane",
        ],
        Family::Gradient => &[
            "visual-tools-start-and-end",
            "visual-tools-skew",
            "visual-tools-p1-p2-and-p3",
        ],
        Family::Crosshair => &[],
    }
}

pub(crate) fn build_chrome(shell: WindowId, cx: &mut App) -> VideoToolChrome {
    let tools = visual_tools(shell, cx);
    let hint = SharedHint::default();
    let rail_hint = hint.clone();
    let rail = cx.new(|_| VisualToolRail::with_hint(tools.clone(), rail_hint));
    let bar = cx.new(|_| VisualSubBar::with_hint(tools.clone(), hint));
    let readout = cx.new(|_| VisualPointerReadout {
        tools: tools.clone(),
        subs: None,
    });
    let stage = cx.new(|_| VisualStageOverlay {
        tools: tools.clone(),
        subs: None,
        fields: ValueFields::default(),
    });
    VideoToolChrome {
        rail: rail.into(),
        bar: bar.into(),
        readout: readout.into(),
        stage: stage.into(),
        typesetting: crate::fullscreen_typesetting::build(tools, cx),
    }
}

pub(crate) fn install_chrome_factory(cx: &mut App) {
    cx.set_global(VideoToolChromeFactory(Rc::new(build_chrome)));
}
