use gpui::{
    App, Context, IntoElement, MouseButton, MouseDownEvent, Render, SharedString, Window, div,
    prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::{HotkeyWindow, I18nHandle, Keymap, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{Family, ToolOption, ToolOptionKind, ToolValue, family_info, rail_order};

use crate::controller::{VisualToolsHandle, toggle_family};

/// Returns the Fluent message ID for a visual tool family's short rail label.
pub const fn family_short_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "visual-tools-pointer",
        Family::Position => "visual-tools-position",
        Family::Move => "visual-tools-move",
        Family::Scale => "visual-tools-scale",
        Family::RotationZ => "visual-tools-rotation",
        Family::RotationXY => "visual-tools-tilt-x-y",
        Family::RectangleClip => "visual-tools-rectangle-clip",
        Family::VectorClip => "visual-tools-vector-clip",
        Family::Drawing => "visual-tools-drawing",
        Family::PositionShifter => "visual-tools-shift-positions",
        Family::Hydra => "visual-tools-all-tags",
        Family::Perspective => "visual-tools-perspective",
        Family::Gradient => "visual-tools-gradient",
        Family::TextOnPath => "visual-tools-text-on-path",
    }
}

/// Returns the Fluent message ID for a visual tool family's tooltip title.
pub const fn family_tooltip_ftl(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "hotkeys-position-pointer",
        Family::Position => "hotkeys-text-positioning",
        Family::Move => "hotkeys-text-moving",
        Family::Scale => "hotkeys-text-scaling",
        Family::RotationZ => "hotkeys-text-z-rotation",
        Family::RotationXY => "hotkeys-text-x-y-rotation",
        Family::RectangleClip => "hotkeys-rectangle-clipping",
        Family::VectorClip => "hotkeys-vector-clipping",
        Family::Drawing => "hotkeys-vector-drawing",
        Family::PositionShifter => "hotkeys-position-shifter",
        Family::Hydra => "hotkeys-hydra",
        Family::Perspective => "hotkeys-perspective",
        Family::Gradient => "hotkeys-gradient",
        Family::TextOnPath => "hotkeys-text-on-path",
    }
}

/// Formats the rail tooltip for `family`, appending the active video-scope hotkey when bound.
pub fn family_tooltip(family: Family, keymap: &Keymap, cx: &App) -> String {
    let name = translate(cx, family_tooltip_ftl(family));
    let symbol = family_info(family).hotkey;
    match keymap.shortcut_for(symbol, Some(HotkeyWindow::Video)) {
        Some(accel) if !accel.is_empty() => format!("{name} ({accel})"),
        _ => name.to_string(),
    }
}

fn translate(cx: &App, ftl_id: &'static str) -> SharedString {
    if let Some(i18n) = cx.try_global::<I18nHandle>() {
        SharedString::from(i18n.0.read(cx).get(ftl_id).into_owned())
    } else {
        SharedString::from(ftl_id)
    }
}

/// Vertical or horizontal rail exposing all 14 visual tool families with Fluent labels and a11y metadata.
#[derive(Default)]
pub struct VisualToolRail;

impl VisualToolRail {
    pub fn new() -> Self {
        Self
    }
}

impl Render for VisualToolRail {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let surface = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let active = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| h.0.read(cx).active_family())
            .unwrap_or(Family::Crosshair);

        let mut rail = div()
            .id("visual-tool-rail")
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]))
            .p(px(ThemeMetrics::SPACING[0]))
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::RADIUS));

        for (idx, &family) in rail_order().iter().enumerate() {
            let checked = active == family;
            let label = translate(cx, family_short_ftl(family));
            let button = div()
                .id(("visual-tool-button", idx))
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(if checked { accent } else { surface })
                .text_color(if checked { on_accent } else { text })
                .a11y_checkbox(label.clone(), checked)
                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _window, cx| {
                    toggle_family(family, cx);
                })
                .child(label);
            rail = rail.child(button);
        }

        rail
    }
}

/// Sub-option and live value strip rendered beside the video canvas for the active visual tool.
#[derive(Default)]
pub struct VisualSubBar;

impl VisualSubBar {
    pub fn new() -> Self {
        Self
    }
}

impl Render for VisualSubBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let surface = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let (options, values): (Vec<ToolOption>, Vec<ToolValue>) =
            if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
                handle.0.update(cx, |ctrl, ctrl_cx| {
                    (ctrl.options(ctrl_cx), ctrl.values(ctrl_cx))
                })
            } else {
                (Vec::new(), Vec::new())
            };

        let mut bar = div()
            .id("visual-sub-bar")
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .p(px(ThemeMetrics::SPACING[0]))
            .bg(surface)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::RADIUS));

        for (idx, opt) in options.into_iter().enumerate() {
            let opt_name = opt.name.clone();
            let next_val = match opt.kind {
                ToolOptionKind::Toggle | ToolOptionKind::Switch => i32::from(!opt.checked),
                ToolOptionKind::Action => 1,
                ToolOptionKind::Choice => opt.index,
            };
            let label = SharedString::from(if opt.tooltip_key.is_empty() {
                opt.name
            } else {
                opt.tooltip_key
            });
            let is_on = opt.checked;
            let button = div()
                .id(("visual-option", idx))
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(if is_on { accent } else { surface })
                .text_color(if is_on { on_accent } else { text })
                .a11y_checkbox(label.clone(), is_on)
                .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _window, cx| {
                    if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
                        handle.0.update(cx, |ctrl, ctrl_cx| {
                            ctrl.set_option(&opt_name, next_val, ctrl_cx);
                        });
                    }
                })
                .child(label);
            bar = bar.child(button);
        }

        for (idx, val) in values.into_iter().enumerate() {
            let label = SharedString::from(val.label);
            let text_val = SharedString::from(val.text);
            let pill = div()
                .id(("visual-value", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ThemeMetrics::SPACING[0]))
                .px(px(ThemeMetrics::SPACING[1]))
                .child(div().text_color(muted).child(label))
                .child(div().text_color(text).child(text_val));
            bar = bar.child(pill);
        }

        bar
    }
}
