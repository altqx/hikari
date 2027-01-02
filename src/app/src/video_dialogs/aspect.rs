use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Div, FocusHandle, IntoElement, Pixels,
    Render, SharedString, Subscription, Window, div, point, prelude::*, px, size,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::{AspectChoice, video_panel_in};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, Popover, Slider, rgba};
use hikari_shell::{
    LocaleDirectionExt as _, MediaSessionChanged, command_window, media_session_in,
    program_direction,
};
use hikari_theme::{TypeRole, UiFont};
use hikari_video::view_model::{aspect_from_slider, aspect_label_number, aspect_slider_value};
use hikari_visual_overlay::{close_stage_popover, has_stage_popover, show_stage_popover};

use super::dummy::show_video_panel;
use super::kit::{tr, tr_args};

const SLIDER_TALLER: i32 = 1_000_000;
const SLIDER_WIDER: i32 = 100_000;
const SLIDER_WIDTH: f32 = 400.0;

fn own_aspect(shell: WindowId, cx: &App) -> Option<f32> {
    let media = media_session_in(shell, cx)?;
    let meta = media.read(cx).timeline().video()?;
    if meta.width <= 0 || meta.height <= 0 {
        return None;
    }
    let shown_w =
        f64::from(meta.width) * f64::from(meta.sar_num.max(1)) / f64::from(meta.sar_den.max(1));
    Some((f64::from(meta.height) / shown_w) as f32)
}

fn current_aspect(shell: WindowId, choice: AspectChoice, cx: &App) -> f32 {
    let chosen = choice.override_ratio().filter(|ratio| *ratio > 0.0);
    chosen
        .map(|width_over_height| (1.0 / width_over_height) as f32)
        .or_else(|| own_aspect(shell, cx))
        .unwrap_or_else(|| last_aspect(shell, cx))
}

fn last_aspect(shell: WindowId, cx: &App) -> f32 {
    video_panel_in(shell, cx).map_or(0.0, |panel| panel.read(cx).stage_aspect_ratio())
}

fn label(aspect: f32, cx: &App) -> String {
    tr_args(
        cx,
        "video-aspect-ratio-017109bc",
        &[("arg1", FluentValue::from(aspect_label_number(aspect)))],
    )
}

fn apply(shell: WindowId, choice: AspectChoice, cx: &mut App) {
    if let Some(panel) = video_panel_in(shell, cx).filter(|panel| panel.read(cx).has_video(cx)) {
        panel.update(cx, |view, cx| view.set_aspect_choice(choice, cx));
    }
}

fn stage_bounds(shell: WindowId, cx: &App) -> Option<Bounds<Pixels>> {
    let stage = video_panel_in(shell, cx)?.read(cx).viewport().stage_rect;
    stage.is_valid().then(|| {
        Bounds::new(
            point(px(stage.x as f32), px(stage.y as f32)),
            size(px(stage.width as f32), px(stage.height as f32)),
        )
    })
}

fn video_opening(shell: WindowId, cx: &App) -> u64 {
    media_session_in(shell, cx).map_or(0, |media| media.read(cx).timeline().video_openings())
}

struct AspectRatioPopover {
    shell: WindowId,
    pointer: Option<gpui::Point<Pixels>>,
    slider_focus: FocusHandle,
    has_taken_window: bool,
    before: AspectChoice,
    slider: i32,
    label: String,
    _media: Option<Subscription>,
}

impl AspectRatioPopover {
    fn new(shell: WindowId, pointer: Option<gpui::Point<Pixels>>, cx: &mut Context<Self>) -> Self {
        let before = video_panel_in(shell, cx)
            .map(|panel| panel.read(cx).aspect_choice())
            .unwrap_or_default();
        let aspect = current_aspect(shell, before, cx);
        let opening = video_opening(shell, cx);
        let media = media_session_in(shell, cx).map(|media| {
            cx.subscribe(&media, move |_, _, event: &MediaSessionChanged, cx| {
                if event.timeline_changed && video_opening(shell, cx) != opening {
                    close_stage_popover(cx);
                }
            })
        });
        Self {
            shell,
            pointer,
            slider_focus: cx.focus_handle().tab_stop(true),
            has_taken_window: false,
            before,
            slider: aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER),
            label: label(aspect, cx),
            _media: media,
        }
    }

    fn moved(&mut self, value: i32, cx: &mut Context<Self>) {
        self.slider = value.clamp(SLIDER_WIDER, SLIDER_TALLER);
        let aspect = aspect_from_slider(self.slider);
        apply(
            self.shell,
            AspectChoice::Custom(f64::from(1.0 / aspect)),
            cx,
        );
        self.label = label(aspect, cx);
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        apply(self.shell, AspectChoice::Auto, cx);
        let aspect = current_aspect(self.shell, AspectChoice::Auto, cx);
        self.slider = aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER);
        self.label = label(aspect, cx);
        cx.notify();
    }

    fn form(&self, cx: &mut Context<Self>) -> Div {
        let dir = program_direction(cx);
        let view = cx.weak_entity();
        let slider = Slider::new(
            "aspect-ratio-slider",
            f64::from(self.slider),
            f64::from(SLIDER_TALLER),
            f64::from(SLIDER_WIDER),
        )
        .aria_label(tr(cx, "video-aspect-ratio-ba72cf54"))
        .track_focus(&self.slider_focus)
        .on_change(move |value, _, cx| {
            let _ = view.update(cx, |this, cx| this.moved(value.round() as i32, cx));
        });
        div()
            .w(px(SLIDER_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_align_for(dir)
            .child(SharedString::from(self.label.clone()))
            .child(div().flex().child(slider))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .justify_between()
                    .text_color(rgba(ControlColours::active(cx).muted))
                    .text_size(UiFont::current(cx).role_size(TypeRole::NOTE))
                    .child(tr(cx, "video-taller"))
                    .child(tr(cx, "video-wider")),
            )
    }
}

impl Render for AspectRatioPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.has_taken_window, true) && !window.is_window_active() {
            window.defer(cx, |window, _| window.activate_window());
        }
        let at = self
            .pointer
            .map(|at| Bounds::new(at, size(px(0.0), px(0.0))));
        let anchor = at.or_else(|| stage_bounds(self.shell, cx));
        let (shell, before) = (self.shell, self.before);
        let reset = Button::new("aspect-ratio-reset", tr(cx, "video-reset"))
            .icon("restore-default")
            .on_click(cx.listener(|this, _, _, cx| this.reset(cx)));
        Popover::new(
            "aspect-ratio-popover",
            anchor,
            tr(cx, "video-change-aspect-ratio-069a699c"),
        )
        .show_title(true)
        .initial_focus(&self.slider_focus)
        .on_keep(|_, cx| close_stage_popover(cx))
        .on_revert(move |_, cx| {
            apply(shell, before, cx);
            close_stage_popover(cx);
        })
        .child(hikari_shell::covers_web_views())
        .child(self.form(cx))
        .child(
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .child(reset),
        )
    }
}

pub(crate) fn open_aspect_ratio(
    pointer: Option<gpui::Point<Pixels>>,
    window: Option<&mut Window>,
    cx: &mut App,
) -> bool {
    let Some(shell) = command_window(window.as_deref(), cx) else {
        return false;
    };
    let Some(panel) = video_panel_in(shell, cx) else {
        return false;
    };
    if has_stage_popover(shell, cx) {
        return true;
    }
    let is_full_screen = panel.read(cx).fullscreen_window().is_some();
    let window: Option<AnyWindowHandle> = window.map(|window| window.window_handle());
    if pointer.is_none() && !is_full_screen {
        cx.defer(move |cx| {
            if let Some(window) = window {
                show_video_panel(window, cx);
            }
        });
    }
    let view = cx.new(|cx| AspectRatioPopover::new(shell, pointer, cx));
    show_stage_popover(shell, view.into(), cx);
    true
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_panel_video::VideoPanelView;
    use hikari_shell::{
        CommandRegistry, I18nEntity, I18nHandle, MediaSessionEntity, MediaSessionHandle,
        WorkspaceEntity, WorkspaceHandle, install_shell_globals, note_window_panel,
        register_shell_window,
    };
    use serde_json::Value;

    use super::*;

    #[gpui::test]
    fn esc_puts_the_ratio_back_and_enter_keeps_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace));
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media));
            hikari_visual_overlay::register(cx);
            crate::video_dialogs::install(cx);
        });
        let window = cx.add_window(|window, cx| {
            let shell = register_shell_window(window, cx);
            let i18n = cx.global::<I18nHandle>().0.clone();
            note_window_panel(&cx.entity(), window, cx);
            let mut panel = VideoPanelView::new(shell, i18n, cx);
            panel.set_dummy_video(1280, 720, cx);
            panel
        });
        let panel = window.root(cx).expect("open");
        let mut window = VisualTestContext::from_window(window.into(), cx);
        let cx = &mut window;
        cx.simulate_resize(size(px(1000.0), px(700.0)));
        let choose_with = |end: &str, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                let command = "video.aspect_ratio_dialog";
                CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx)
                    .expect("opens");
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("right right");
            let shown = panel.read_with(cx, |panel, _| panel.aspect_choice());
            cx.simulate_keystrokes(end);
            cx.run_until_parked();
            assert!(!cx.update(|_, cx| has_stage_popover(WindowId(0), cx)));
            (shown, panel.read_with(cx, |panel, _| panel.aspect_choice()))
        };
        let (shown, after) = choose_with("escape", cx);
        assert_ne!(shown, AspectChoice::Auto, "the video follows the slider");
        assert_eq!(after, AspectChoice::Auto);
        let (shown, after) = choose_with("enter", cx);
        assert_eq!(after, shown);
        assert_ne!(after, AspectChoice::Auto);
    }
}
