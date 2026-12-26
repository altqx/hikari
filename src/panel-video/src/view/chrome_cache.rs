use std::fmt::Write as _;
use std::rc::Rc;

use gpui::{
    App, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, WeakEntity, Window, div, px,
};
use hikari_shell::controls::accessible_slider;
use hikari_shell::{I18nEntity, LayoutDirection, LocaleDirectionExt as _, active_theme};
use hikari_theme::ThemeRole;

use super::{SliderDrag, VOLUME_MIN_STEPS, VideoPanelView, volume_slider_ratio};
use crate::transport::{
    CONTROLS_SPACING, ICON_BUTTON_SIZE, SliderBounds, TransportPalette, VOLUME_SLIDER_WIDTH, icon,
    icon_button, slider, tool_separator,
};

const SEPARATOR_WIDTH: f32 = 14.0;
const VOLUME_ICON_SIZE: f32 = 16.0;
const VOLUME_GAP: f32 = 2.0;

pub(super) const TRANSPORT_BUTTONS_WIDTH: f32 =
    5.0 * ICON_BUTTON_SIZE + SEPARATOR_WIDTH + 5.0 * CONTROLS_SPACING;
pub(super) const VOLUME_CONTROL_WIDTH: f32 = VOLUME_ICON_SIZE + VOLUME_GAP + VOLUME_SLIDER_WIDTH;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct PaletteKey {
    text: u32,
    disabled: u32,
    hover: u32,
    pressed: u32,
    select: u32,
    line: u32,
    accent: u32,
    panel: u32,
    control: u32,
}

impl PaletteKey {
    pub(super) fn from_app(cx: &App) -> Self {
        let roles = &active_theme(cx).roles;
        Self {
            text: roles.get(ThemeRole::Text).0,
            disabled: roles.get(ThemeRole::Disabled).0,
            hover: roles.get(ThemeRole::Hover).0,
            pressed: roles.get(ThemeRole::Pressed).0,
            select: roles.get(ThemeRole::Select).0,
            line: roles.get(ThemeRole::Line).0,
            accent: roles.get(ThemeRole::Accent).0,
            panel: roles.get(ThemeRole::Panel).0,
            control: roles.get(ThemeRole::Control).0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct TransportButtonsSnapshot {
    pub(super) has_video: bool,
    pub(super) playing: bool,
    pub(super) can_prev: bool,
    pub(super) can_next: bool,
    pub(super) dir: LayoutDirection,
    pub(super) locale_gen: u64,
    pub(super) keymap_gen: u64,
    pub(super) palette: PaletteKey,
}

impl Default for TransportButtonsSnapshot {
    fn default() -> Self {
        Self {
            has_video: false,
            playing: false,
            can_prev: false,
            can_next: false,
            dir: LayoutDirection::Ltr,
            locale_gen: 0,
            keymap_gen: 0,
            palette: PaletteKey::default(),
        }
    }
}

pub(super) struct VideoTransportButtonsView {
    panel: WeakEntity<VideoPanelView>,
    i18n: gpui::Entity<I18nEntity>,
    snapshot: TransportButtonsSnapshot,
    render_count: u64,
}

impl VideoTransportButtonsView {
    pub(super) fn new(panel: WeakEntity<VideoPanelView>, i18n: gpui::Entity<I18nEntity>) -> Self {
        Self {
            panel,
            i18n,
            snapshot: TransportButtonsSnapshot::default(),
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement {
            flex_shrink: Some(0.0),
            ..StyleRefinement::default()
        };
        style.size.width = Some(px(TRANSPORT_BUTTONS_WIDTH).into());
        style.size.height = Some(px(ICON_BUTTON_SIZE).into());
        style
    }

    pub(super) fn snapshot(&self) -> TransportButtonsSnapshot {
        self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: TransportButtonsSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: &'static str,
        role: &str,
        label: SharedString,
        enabled: bool,
        action: &'static str,
        pal: &TransportPalette,
        window: &Window,
        cx: &App,
    ) -> gpui::Stateful<gpui::Div> {
        let button = icon_button(id, role, label, enabled, false, pal, window, cx);
        if !enabled {
            return button;
        }
        let panel = self.panel.clone();
        button.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let _ = panel.update(cx, |this, cx| {
                if !this.trigger_button_gesture(action, ev.modifiers, ev.position, window, cx) {
                    this.run_transport_action(action, window, cx);
                }
            });
        })
    }
}

impl Render for VideoTransportButtonsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let snap = self.snapshot;
        let pal = TransportPalette::from_app(cx);
        let play_role = if snap.playing {
            "media-pause"
        } else {
            "media-play"
        };
        let play_text = if snap.playing {
            self.tr("video-pause", cx)
        } else {
            self.tr("video-play", cx)
        };
        let prev_text = self.tr("video-previous-frame", cx);
        let next_text = self.tr("video-next-frame", cx);
        let play_line_text = self.tr("video-play-the-current-line", cx);
        let stop_text = self.tr("video-stop", cx);

        div()
            .id("video-transport-buttons")
            .size_full()
            .flex()
            .flex_row_for(snap.dir)
            .items_center()
            .gap(px(CONTROLS_SPACING))
            .child(self.button(
                "video-prev-frame-btn",
                "frame-previous",
                prev_text,
                snap.has_video && snap.can_prev,
                "GLOBAL_PREVIOUS_FRAME",
                &pal,
                window,
                cx,
            ))
            .child(self.button(
                "video-play-btn",
                play_role,
                play_text,
                snap.has_video,
                "VIDEO_PLAY_PAUSE",
                &pal,
                window,
                cx,
            ))
            .child(self.button(
                "video-next-frame-btn",
                "frame-next",
                next_text,
                snap.has_video && snap.can_next,
                "GLOBAL_NEXT_FRAME",
                &pal,
                window,
                cx,
            ))
            .child(tool_separator(&pal))
            .child(self.button(
                "video-play-line-btn",
                "play-line",
                play_line_text,
                snap.has_video,
                "GLOBAL_PLAY_ACTUAL_LINE",
                &pal,
                window,
                cx,
            ))
            .child(self.button(
                "video-stop-btn",
                "media-stop",
                stop_text,
                snap.has_video,
                "VIDEO_STOP",
                &pal,
                window,
                cx,
            ))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct VolumeControlSnapshot {
    pub(super) has_video: bool,
    pub(super) muted: bool,
    pub(super) volume_steps: i32,
    pub(super) dragging: bool,
    pub(super) dir: LayoutDirection,
    pub(super) locale_gen: u64,
    pub(super) palette: PaletteKey,
}

impl Default for VolumeControlSnapshot {
    fn default() -> Self {
        Self {
            has_video: false,
            muted: false,
            volume_steps: 0,
            dragging: false,
            dir: LayoutDirection::Ltr,
            locale_gen: 0,
            palette: PaletteKey::default(),
        }
    }
}

pub(super) struct VideoVolumeView {
    panel: WeakEntity<VideoPanelView>,
    i18n: gpui::Entity<I18nEntity>,
    bounds: SliderBounds,
    snapshot: VolumeControlSnapshot,
    render_count: u64,
}

impl VideoVolumeView {
    pub(super) fn new(
        panel: WeakEntity<VideoPanelView>,
        i18n: gpui::Entity<I18nEntity>,
        bounds: SliderBounds,
    ) -> Self {
        Self {
            panel,
            i18n,
            bounds,
            snapshot: VolumeControlSnapshot::default(),
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement {
            flex_shrink: Some(0.0),
            ..StyleRefinement::default()
        };
        style.size.width = Some(px(VOLUME_CONTROL_WIDTH).into());
        style.size.height = Some(px(ICON_BUTTON_SIZE).into());
        style
    }

    pub(super) fn snapshot(&self) -> VolumeControlSnapshot {
        self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: VolumeControlSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }
}

impl Render for VideoVolumeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let snap = self.snapshot;
        let pal = TransportPalette::from_app(cx);
        let role = if snap.muted { "volume-muted" } else { "volume" };
        let ratio = if snap.muted {
            0.0
        } else {
            volume_slider_ratio(snap.volume_steps)
        };
        let label = SharedString::from(self.i18n.read(cx).get("video-volume").into_owned());
        let steps = if snap.muted {
            VOLUME_MIN_STEPS
        } else {
            snap.volume_steps
        };
        let panel_change = self.panel.clone();
        let on_change = snap.has_video.then(|| {
            Rc::new(move |value: f64, _: &mut Window, cx: &mut App| {
                let _ = panel_change.update(cx, |this, cx| {
                    this.change_volume(Some(value as i32), cx);
                });
            }) as hikari_shell::controls::ValueHandler
        });
        let mut track = accessible_slider(
            slider(
                "video-volume",
                ratio,
                snap.has_video,
                snap.dragging,
                &self.bounds,
                snap.dir,
                &pal,
            )
            .w(px(VOLUME_SLIDER_WIDTH))
            .h(px(ICON_BUTTON_SIZE)),
            f64::from(steps),
            (f64::from(VOLUME_MIN_STEPS), 0.0),
            1.0,
            on_change,
        )
        .aria_label(label);
        if snap.has_video {
            let panel = self.panel.clone();
            track = track.on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.begin_slider_drag(SliderDrag::Volume, ev.position.x, cx);
                });
            });
        }
        div()
            .size_full()
            .flex()
            .flex_row_for(snap.dir)
            .items_center()
            .gap(px(VOLUME_GAP))
            .children(icon(
                role,
                VOLUME_ICON_SIZE,
                pal.ink(snap.has_video),
                pal.accent_colour,
                window,
                cx,
            ))
            .child(track)
    }
}

#[derive(Default)]
pub(super) struct FrameReadoutCache {
    locale_gen: u64,
    pattern: Option<(String, String, String, bool)>,
}

impl FrameReadoutCache {
    pub(super) fn format(
        &mut self,
        i18n: &I18nEntity,
        frame: i64,
        frame_count: i64,
    ) -> Option<String> {
        let generation = i18n.generation();
        if self.locale_gen != generation || self.pattern.is_none() {
            const S1: &str = "\u{E000}";
            const S2: &str = "\u{E001}";
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", S1);
            args.set("arg2", S2);
            let sample = i18n.format("video-frame-e9268061", &args);
            self.locale_gen = generation;
            self.pattern = match (sample.find(S1), sample.find(S2)) {
                (Some(p1), Some(p2)) if p1 < p2 => Some((
                    sample[..p1].to_owned(),
                    sample[p1 + S1.len()..p2].to_owned(),
                    sample[p2 + S2.len()..].to_owned(),
                    false,
                )),
                (Some(p1), Some(p2)) if p2 < p1 => Some((
                    sample[..p2].to_owned(),
                    sample[p2 + S2.len()..p1].to_owned(),
                    sample[p1 + S1.len()..].to_owned(),
                    true,
                )),
                _ => None,
            };
        }
        let (prefix, mid, suffix, swapped) = self.pattern.as_ref()?;
        let mut out = String::with_capacity(prefix.len() + mid.len() + suffix.len() + 24);
        out.push_str(prefix);
        if *swapped {
            let _ = write!(out, "{frame_count}{mid}{frame}");
        } else {
            let _ = write!(out, "{frame}{mid}{frame_count}");
        }
        out.push_str(suffix);
        Some(out)
    }
}
