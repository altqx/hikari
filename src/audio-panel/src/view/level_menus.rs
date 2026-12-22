use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontFeatures, FontWeight, IntoElement,
    Pixels, ScrollDelta, ScrollEvent, SharedString, Subscription, WeakEntity, Window, accesskit,
    div, prelude::*, px, relative,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_audio_core::audio_scale_from_slider;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{Slider, with_tooltip};
use hikari_shell::{
    CommandError, CommandRegistry, MenuItem, SettingsHandle, context_menu_for, update_context_menu,
};
use hikari_theme::{TypeRole, UiFontStyled};
use serde_json::{Value, json};

use super::tap::{TapPalette, render_keycap};
use super::tap_menu::SPEEDS;
use super::{AudioMenu, AudioPanelPlayer, AudioPanelView, SCROLLBAR_THICKNESS, active_audio_panel};
use crate::buttons;

const CMD_LINK: &str = "audio.link_sliders";
const CMD_RESET_ZOOM: &str = "audio.reset_zoom";
const CMD_OUTPUT_DEVICE: &str = "audio.output_device";
const OUTPUT_CHOICES: &str = "AUDIO_OUTPUT_CHOICES";
const OPEN_SETTINGS: &str = "GLOBAL_SETTINGS";
const OUTPUT_DEVICE_LINK: &str = "hikarisub://settings/audio.outputDevice";
const DEFAULT_ZOOM: i32 = 50;
const ROW_WIDTH: f32 = 320.0;
const ROW_HEIGHT: f32 = 32.0;
const ROW_MARGIN: f32 = 12.0;
const ROW_SPACING: f32 = 10.0;
const LABEL_WIDTH: f32 = 76.0;
const READOUT_WIDTH: f32 = 44.0;
const HINT_LEFT: f32 = ROW_MARGIN + LABEL_WIDTH + ROW_SPACING;
const VOLUME_STEP: i32 = 5;
const ROTATION_PER_NOTCH: f32 = 120.0;
/// gpui reports three lines for one notch of a mouse wheel.
const ROTATION_PER_LINE: f32 = ROTATION_PER_NOTCH / 3.0;
const ROTATION_PER_PIXEL: f32 = 8.0;
const FIRST_KEY: char = '\u{1}';
const SECOND_KEY: char = '\u{2}';

#[derive(Clone, Copy)]
enum Row {
    Horizontal,
    Vertical,
    ZoomHint,
    Volume,
    LinkedNote,
    Speed,
    SpeedHint,
    OutputHeading,
}

struct LevelMenuRow {
    row: Row,
    panel: WeakEntity<AudioPanelView>,
    _panel: Subscription,
}

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

/// The wheel movement in Qt's unit: 120 for one notch away from the user.
pub(super) fn wheel_rotation(event: &ScrollEvent) -> f32 {
    let (x, y) = match event.delta {
        ScrollDelta::Lines(lines) => (lines.x * ROTATION_PER_LINE, lines.y * ROTATION_PER_LINE),
        ScrollDelta::Pixels(pixels) => (
            f32::from(pixels.x) * ROTATION_PER_PIXEL,
            f32::from(pixels.y) * ROTATION_PER_PIXEL,
        ),
    };
    if y != 0.0 {
        y
    } else if event.modifiers.shift {
        x
    } else {
        -x
    }
}

/// Adds `rotation` to `rest` and takes the whole notches out of it.
pub(super) fn whole_notches(rest: &mut f32, rotation: f32) -> i32 {
    if rotation * *rest < 0.0 {
        *rest = 0.0;
    }
    *rest += rotation;
    let notches = (*rest / ROTATION_PER_NOTCH).trunc();
    *rest -= notches * ROTATION_PER_NOTCH;
    notches as i32
}

fn labelled_row(label: SharedString, pal: &TapPalette) -> Div {
    div()
        .w_full()
        .min_w(px(ROW_WIDTH))
        .h(px(ROW_HEIGHT))
        .px(px(ROW_MARGIN))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(ROW_SPACING))
        .text_color(pal.text)
        .child(
            div()
                .w(px(LABEL_WIDTH))
                .flex_shrink_0()
                .truncate()
                .child(label),
        )
}

fn note(text: SharedString, pal: &TapPalette, cx: &App) -> Div {
    div()
        .type_role(TypeRole::NOTE, cx)
        .text_color(pal.muted)
        .whitespace_nowrap()
        .child(text)
}

impl LevelMenuRow {
    fn slider_row(
        &self,
        id: &'static str,
        label: SharedString,
        readout: SharedString,
        (from, to, value): (i32, i32, i32),
        set: fn(&mut AudioPanelView, i32, &mut Context<AudioPanelView>),
        pal: &TapPalette,
    ) -> AnyElement {
        let panel = self.panel.clone();
        labelled_row(label.clone(), pal)
            .child(
                Slider::new(id, f64::from(value), f64::from(from), f64::from(to))
                    .step(1.0)
                    .aria_label(label)
                    .on_change(move |value, _, cx| {
                        let _ = panel.update(cx, |panel, cx| set(panel, value.round() as i32, cx));
                    }),
            )
            .child(
                div()
                    .w(px(READOUT_WIDTH))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .font_weight(FontWeight::BOLD)
                    .font_features(tabular_figures())
                    .child(readout),
            )
            .into_any_element()
    }

    fn speed_row(&self, panel: &AudioPanelView, pal: &TapPalette, cx: &App) -> AnyElement {
        let label = panel.tr("audio-speed-0580d67f", cx);
        let current = panel.audio_settings.speed_percent;
        let mut segments = div()
            .id("audio-speed")
            .flex_1()
            .h(px(26.0))
            .p(px(1.0))
            .flex()
            .flex_row()
            .rounded(px(3.0))
            .border_1()
            .border_color(pal.control)
            .role(accesskit::Role::Group)
            .aria_label(label.clone());
        for (index, percent) in SPEEDS.into_iter().enumerate() {
            let checked = percent == current;
            let text = panel.tr1("audio-text-e8b83648", &percent.to_string(), cx);
            let (hover, line) = (pal.raised, pal.line);
            let target = self.panel.clone();
            let mut segment = div()
                .id(("audio-speed-segment", index))
                .relative()
                .w(relative(1.0 / SPEEDS.len() as f32))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .font_features(tabular_figures())
                .role(accesskit::Role::RadioButton)
                .aria_label(text.clone())
                .aria_toggled(if checked {
                    accesskit::Toggled::True
                } else {
                    accesskit::Toggled::False
                })
                .on_click(move |_: &ClickEvent, _, cx| {
                    let _ = target.update(cx, |panel, cx| {
                        panel.set_speed_percent(i64::from(percent), cx);
                    });
                });
            if checked {
                segment = segment.bg(pal.select).font_weight(FontWeight::BOLD).child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(2.0))
                        .bg(pal.accent),
                );
            } else {
                segment = segment.hover(move |s| s.bg(hover));
            }
            if index > 0 {
                segment = segment.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(1.0))
                        .bg(line),
                );
            }
            segments = segments.child(segment.child(text));
        }
        labelled_row(label, pal).child(segments).into_any_element()
    }

    fn speed_hint(panel: &AudioPanelView, pal: &TapPalette, cx: &App) -> AnyElement {
        let mut row = div()
            .pl(px(HINT_LEFT))
            .pr(px(ROW_MARGIN))
            .pb(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(note(panel.tr("audio-pitch-is-kept", cx), pal, cx));
        let keys = (
            panel.bound_audio_key("AUDIO_SPEED_DOWN", cx),
            panel.bound_audio_key("AUDIO_SPEED_UP", cx),
        );
        let (Some(slower), Some(faster)) = keys else {
            return row.into_any_element();
        };
        let sentence = panel.tr2(
            "audio-and-change-the-speed",
            &FIRST_KEY.to_string(),
            &SECOND_KEY.to_string(),
            cx,
        );
        for piece in sentence.split_inclusive([FIRST_KEY, SECOND_KEY]) {
            let text = piece.trim_end_matches([FIRST_KEY, SECOND_KEY]).trim();
            if !text.is_empty() {
                row = row.child(note(SharedString::from(text.to_owned()), pal, cx));
            }
            let key = match piece.chars().last() {
                Some(FIRST_KEY) => Some(("audio-slower-key", &slower)),
                Some(SECOND_KEY) => Some(("audio-faster-key", &faster)),
                _ => None,
            };
            if let Some((id, key)) = key {
                row = row.child(render_keycap(id, SharedString::from(key.clone()), pal, cx));
            }
        }
        row.into_any_element()
    }

    fn output_heading(
        panel: &AudioPanelView,
        pal: &TapPalette,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        div()
            .w_full()
            .pl(px(ROW_MARGIN))
            .pr(px(ROW_MARGIN))
            .pt(px(7.0))
            .pb(px(3.0))
            .border_t_1()
            .border_color(pal.line)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .children(buttons::icon(
                "audio-output",
                pal.text_colour,
                pal.accent_colour,
                window,
                cx,
            ))
            .child(
                div()
                    .text_color(pal.muted)
                    .font_weight(FontWeight::BOLD)
                    .child(panel.tr("audio-output-device", cx)),
            )
            .into_any_element()
    }
}

impl Render for LevelMenuRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(entity) = self.panel.upgrade() else {
            return div().into_any_element();
        };
        let panel = entity.read(cx);
        let pal = TapPalette::from_app(cx);
        let settings = &panel.audio_settings;
        match self.row {
            Row::Horizontal => self.slider_row(
                "audio-horizontal-zoom",
                panel.tr("audio-horizontal", cx),
                panel.magnification_text(cx),
                (100, 0, settings.horizontal_zoom),
                |panel, value, cx| panel.set_horizontal_zoom(value, 0.5, cx),
                &pal,
            ),
            Row::Vertical => self.slider_row(
                "audio-vertical-zoom",
                panel.tr("audio-vertical", cx),
                SharedString::from(settings.vertical_zoom.to_string()),
                (1, 100, settings.vertical_zoom),
                AudioPanelView::set_vertical_zoom,
                &pal,
            ),
            Row::Volume => self.slider_row(
                "audio-volume",
                panel.tr("audio-volume-0c6d3a0e", cx),
                SharedString::from(settings.effective_volume().to_string()),
                (1, 100, settings.effective_volume()),
                AudioPanelView::set_volume,
                &pal,
            ),
            Row::ZoomHint => note(panel.tr("audio-shift-wheel-and-ctrl-wheel", cx), &pal, cx)
                .px(px(ROW_MARGIN))
                .pt(px(2.0))
                .pb(px(4.0))
                .into_any_element(),
            Row::LinkedNote if settings.link => {
                note(panel.tr("audio-linked-to-vertical-stretch", cx), &pal, cx)
                    .pl(px(HINT_LEFT))
                    .pb(px(4.0))
                    .into_any_element()
            }
            Row::LinkedNote => div().into_any_element(),
            Row::Speed => self.speed_row(panel, &pal, cx),
            Row::SpeedHint => Self::speed_hint(panel, &pal, cx),
            Row::OutputHeading => Self::output_heading(panel, &pal, window, cx),
        }
    }
}

pub(super) fn measured(face: impl IntoElement, bounds: Rc<Cell<Option<Bounds<Pixels>>>>) -> Div {
    div()
        .flex_shrink_0()
        .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
        .child(face)
}

/// Shows the new list of output devices in the audio panel's open output menu, if there is one.
pub fn output_devices_changed(cx: &mut App) {
    let Some(panel) = active_audio_panel(cx) else {
        return;
    };
    let Some(window) = panel.read(cx).output_menu_window() else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        let rows = panel.update(cx, |panel, cx| panel.output_menu_rows(false, cx));
        update_context_menu(window, cx, rows);
    });
}

impl AudioPanelView {
    pub(super) fn menu_is_open(&self, menu: AudioMenu, window: &Window, cx: &App) -> bool {
        self.open_menu == Some(menu)
            && context_menu_for(window.window_handle().window_id(), cx)
                .is_some_and(|host| host.read(cx).is_open())
    }

    fn magnification_text(&self, cx: &App) -> SharedString {
        let percent = self.view.samples_percent().clamp(1, 100);
        let magnification = (f64::from(DEFAULT_ZOOM) / f64::from(percent)).powi(3);
        let number = if magnification >= 10.0 {
            format!("{}", magnification.round())
        } else {
            format!("{magnification:.1}")
        };
        self.tr1("audio-text-29af9293", &number, cx)
    }

    pub(super) fn render_zoom_button(
        &self,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        const ID: &str = "audio-zoom";
        let open = self.menu_is_open(AudioMenu::Zoom, window, cx);
        let readout = self.magnification_text(cx);
        let name = format!("{} {readout}", self.tr("audio-zoom", cx));
        let group = SharedString::from(ID);
        let button = div()
            .id(ID)
            .group(group.clone())
            .relative()
            .h(px(buttons::BUTTON_SIZE))
            .pl(px(4.0))
            .pr(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .rounded(px(4.0))
            .child(buttons::state_overlay(ID, group, open, ink))
            .children(buttons::icon("zoom", ink.text, ink.accent, window, cx))
            .child(
                div()
                    .text_color(TapPalette::from_app(cx).muted)
                    .font_features(tabular_figures())
                    .child(readout),
            )
            .a11y_button(SharedString::from(name))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.open_split_menu(AudioMenu::Zoom, event.position(), window, cx);
            }));
        let tip = self.tr("audio-zoom-horizontal-and-vertical-stretching", cx);
        measured(
            with_tooltip(button, Some(tip)),
            Rc::clone(&self.zoom_face_bounds),
        )
    }

    pub(super) fn render_output_button(
        &self,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let volume = self.audio_settings.effective_volume();
        let speed = self.audio_settings.speed_percent;
        let role = if volume > 66 {
            "volume"
        } else if volume > 20 {
            "volume-low"
        } else {
            "volume-quiet"
        };
        let device = self.output_device_name(cx);
        let mut tip = if device.is_empty() {
            self.tr1("audio-volume-34f01cdf", &volume.to_string(), cx)
        } else {
            self.tr2(
                "audio-volume-output-device",
                &volume.to_string(),
                &device,
                cx,
            )
        }
        .to_string();
        if speed != 100 {
            tip.push('\n');
            tip.push_str(&self.tr1("audio-speed-21c1cb17", &speed.to_string(), cx));
        }
        let mut button = buttons::button(
            "audio-output",
            role,
            self.tr("audio-volume-and-output-device", cx),
            SharedString::from(tip),
            false,
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
            this.open_split_menu(AudioMenu::Output, event.position(), window, cx);
        }))
        .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            let notches = whole_notches(&mut this.speaker_wheel_rest, wheel_rotation(event));
            if notches != 0 {
                let volume = this.audio_settings.effective_volume() + VOLUME_STEP * notches;
                this.set_volume(volume.clamp(1, 100), cx);
            }
        }));
        if self.menu_is_open(AudioMenu::Output, window, cx) {
            button = button.bg(ink.pressed);
        }
        if speed != 100 {
            button = button.child(
                div()
                    .absolute()
                    .right(px(1.0))
                    .bottom(px(1.0))
                    .child(buttons::commit_mark(speed.to_string(), ink)),
            );
        }
        measured(button, Rc::clone(&self.output_face_bounds))
    }

    fn output_device_name(&self, cx: &App) -> SharedString {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
            return SharedString::default();
        };
        if settings
            .text(ids::AUDIO_OUTPUT_DEVICE, WindowId(0))
            .is_empty()
        {
            self.tr("options-system-default", cx)
        } else {
            SharedString::from(settings.text(ids::AUDIO_OUTPUT_DEVICE_NAME, WindowId(0)))
        }
    }

    fn output_menu_window(&self) -> Option<gpui::AnyWindowHandle> {
        self.menu_window
            .filter(|_| self.open_menu == Some(AudioMenu::Output))
    }

    fn level_row(row: Row, cx: &mut Context<Self>) -> MenuItem {
        let panel = cx.entity();
        MenuItem::view(cx.new(|cx| LevelMenuRow {
            row,
            panel: panel.downgrade(),
            _panel: cx.observe(&panel, |_, _, cx| cx.notify()),
        }))
    }

    pub(super) fn zoom_menu_rows(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        self.register_link_command(cx);
        vec![
            Self::level_row(Row::Horizontal, cx),
            Self::level_row(Row::Vertical, cx),
            MenuItem::from(
                MenuItem::literal(CMD_LINK, self.tr("audio-link-the-volume-and-stretch", cx))
                    .icon("link"),
            ),
            MenuItem::Separator,
            MenuItem::from(
                MenuItem::literal(CMD_RESET_ZOOM, self.tr("audio-reset-zoom", cx))
                    .icon("zoom-reset")
                    .enabled(true),
            ),
            Self::level_row(Row::ZoomHint, cx),
        ]
    }

    pub(super) fn output_menu_rows(&self, refresh: bool, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let mut rows = vec![
            Self::level_row(Row::Volume, cx),
            Self::level_row(Row::LinkedNote, cx),
            Self::level_row(Row::Speed, cx),
            Self::level_row(Row::SpeedHint, cx),
            Self::level_row(Row::OutputHeading, cx),
        ];
        rows.extend(self.output_device_rows(refresh, cx));
        rows.push(MenuItem::Separator);
        rows.push(MenuItem::from(
            MenuItem::literal(OPEN_SETTINGS, self.tr("audio-audio-settings", cx))
                .args(json!({ "link": OUTPUT_DEVICE_LINK }))
                .icon("settings-audio")
                .enabled(true),
        ));
        rows
    }

    fn output_device_rows(&self, refresh: bool, cx: &mut Context<Self>) -> Vec<MenuItem> {
        let choices = CommandRegistry::dispatch_global(
            OUTPUT_CHOICES,
            &json!({ "refresh": refresh }),
            None,
            cx,
        )
        .unwrap_or_default();
        let column = |key: &str| {
            choices
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let labels = column("labels");
        if labels.is_empty() {
            return vec![MenuItem::from(
                MenuItem::literal(CMD_OUTPUT_DEVICE, self.tr("audio-looking-for-devices", cx))
                    .enabled(false)
                    .radio(false),
            )];
        }
        let chosen = choices.get("index").and_then(Value::as_u64);
        labels
            .iter()
            .zip(column("ids").into_iter().zip(column("names")))
            .enumerate()
            .map(|(index, (label, (id, name)))| {
                let label = label.as_str().unwrap_or_default().to_owned();
                MenuItem::from(
                    MenuItem::literal(CMD_OUTPUT_DEVICE, SharedString::from(label))
                        .args(json!({ "id": id, "name": name }))
                        .enabled(true)
                        .radio(chosen == Some(index as u64)),
                )
            })
            .collect()
    }

    fn register_link_command(&self, cx: &mut Context<Self>) {
        if !cx.has_global::<CommandRegistry>() {
            return;
        }
        let run = cx.entity().downgrade();
        let check = cx.entity().downgrade();
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(CMD_LINK, move |_args, _window, cx| {
                run.update(cx, |panel, cx| {
                    panel.set_linked(!panel.audio_settings.link, cx);
                })
                .map_err(|_| CommandError::Execution("audio panel closed".to_owned()))?;
                Ok(Value::Null)
            });
            reg.set_checked(CMD_LINK, move |cx| {
                check
                    .upgrade()
                    .is_some_and(|panel| panel.read(cx).audio_settings.link)
            });
        });
    }

    /// Runs a row of the zoom or output menu; `false` when its registered command should run.
    pub(super) fn run_level_menu_row(
        &mut self,
        command: &str,
        args: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            CMD_RESET_ZOOM => {
                self.set_horizontal_zoom(DEFAULT_ZOOM, 0.5, cx);
                self.set_vertical_zoom(DEFAULT_ZOOM, cx);
            }
            CMD_OUTPUT_DEVICE => {
                // MUST KILL: the name goes first; the player reads it when the id changes
                for (id, key) in [
                    (ids::AUDIO_OUTPUT_DEVICE_NAME, "name"),
                    (ids::AUDIO_OUTPUT_DEVICE, "id"),
                ] {
                    let value = args.get(key).and_then(Value::as_str).unwrap_or_default();
                    self.store_setting(id, SettingValue::Text(value.to_owned()), cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn store_setting(&self, id: &'static str, value: SettingValue, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(id, value, cx);
            });
        }
    }

    fn store_level(&self, id: &'static str, value: i32, cx: &mut Context<Self>) {
        self.store_setting(id, SettingValue::Int(i64::from(value)), cx);
    }

    /// Stretches the waveform, keeping the point at `anchor` (0 to 1 across it) in place.
    pub(super) fn set_horizontal_zoom(&mut self, value: i32, anchor: f32, cx: &mut Context<Self>) {
        self.audio_settings.horizontal_zoom = value;
        self.view
            .set_samples_percent(value, true, anchor, SCROLLBAR_THICKNESS);
        self.store_level(ids::AUDIO_HORIZONTAL_ZOOM, value, cx);
        cx.notify();
    }

    pub(super) fn set_vertical_zoom(&mut self, value: i32, cx: &mut Context<Self>) {
        self.apply_vertical_zoom(value, cx);
        if self.audio_settings.link {
            self.audio_settings.volume = value;
            self.store_level(ids::AUDIO_VOLUME, value, cx);
        }
        self.push_volume(cx);
    }

    fn apply_vertical_zoom(&mut self, value: i32, cx: &mut Context<Self>) {
        self.audio_settings.vertical_zoom = value;
        self.view.set_scale(audio_scale_from_slider(value));
        self.store_level(ids::AUDIO_VERTICAL_ZOOM, value, cx);
        cx.notify();
    }

    pub(super) fn set_volume(&mut self, value: i32, cx: &mut Context<Self>) {
        self.audio_settings.volume = value;
        self.store_level(ids::AUDIO_VOLUME, value, cx);
        if self.audio_settings.link {
            self.apply_vertical_zoom(value, cx);
        }
        self.push_volume(cx);
        cx.notify();
    }

    pub(super) fn set_linked(&mut self, linked: bool, cx: &mut Context<Self>) {
        self.audio_settings.link = linked;
        if linked {
            let volume = self.audio_settings.vertical_zoom.clamp(1, 100);
            self.audio_settings.volume = volume;
            self.store_level(ids::AUDIO_VOLUME, volume, cx);
        }
        self.set_bool_setting(ids::AUDIO_LINK, linked, cx);
        self.push_volume(cx);
        cx.notify();
    }

    pub(super) fn push_volume(&mut self, cx: &App) {
        self.playback_volume = self.audio_settings.playback_volume();
        if let Some(player) = cx.try_global::<AudioPanelPlayer>() {
            player.0.set_volume(self.playback_volume);
        }
    }

    pub(super) fn on_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(bounds) = self
            .canvas_bounds
            .filter(|bounds| bounds.contains(&event.position))
        else {
            return;
        };
        if !self.has_audio() {
            return;
        }
        let rotation = wheel_rotation(event);
        let held = event.modifiers;
        if held.control && !held.shift && !held.alt && !held.platform {
            let step = whole_notches(&mut self.zoom_wheel_rest, rotation);
            if step != 0 {
                let value = (self.audio_settings.vertical_zoom + step).clamp(1, 100);
                self.set_vertical_zoom(value, cx);
            }
        } else if held.shift != self.audio_settings.wheel_default_to_zoom {
            let step = whole_notches(&mut self.zoom_wheel_rest, rotation);
            if step != 0 {
                let along = (event.position.x - bounds.origin.x) / bounds.size.width;
                let value = (self.audio_settings.horizontal_zoom - step).clamp(0, 100);
                self.set_horizontal_zoom(value, along, cx);
            }
        } else {
            let columns = -rotation * self.view.width() as f32 / 360.0;
            let position = self.view.position() + columns as i64;
            self.view
                .update_position(position, false, SCROLLBAR_THICKNESS);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_wheel_steps_add_up_to_whole_notches_until_the_wheel_turns_back() {
        let mut rest = 0.0;
        let taken = [40.0, 40.0, 40.0, 300.0, -60.0, -60.0]
            .map(|rotation| whole_notches(&mut rest, rotation));
        assert_eq!(taken, [0, 0, 1, 2, 0, -1]);
        assert_eq!(rest, 0.0);
    }
}
