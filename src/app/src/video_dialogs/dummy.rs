use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Entity,
    FocusHandle, Focusable, IntoElement, Pixels, Render, SharedString, Subscription, Window,
    canvas, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_editor_core::ass_colour_text;
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    CheckBox, ComboBox, ControlColours, EditableComboBox, FooterRole, SpinBox, SpinBoxEvent,
    drawn_button, footer_buttons, rgba, with_tooltip,
};
use hikari_shell::{
    AppDialog, ColourPickerOptions, ColourPopover, ColourPopoverEvent, DialogContent,
    DialogWindowSpec, I18nHandle, LocaleDirectionExt as _, Modality, SettingsHandle, TagColour,
    dialog_window_handle, program_direction, show_dialog_window,
};
use hikari_video::sources::{dummy_video_frames, dummy_video_text};

use super::kit::{
    accept_only, column, form, monospace_field, note, push_button, text_input, tr, tr_args,
};
use crate::video_open::open_video;
use crate::video_wiring::ensure_video_panel_visible;

const DIALOG_ID: &str = "dummyVideo";
const RESOLUTIONS: [&str; 11] = [
    "640x480 (SD fullscreen)",
    "704x480 (SD anamorphic)",
    "640x360 (SD widescreen)",
    "704x396 (SD widescreen)",
    "640x352 (SD widescreen MOD16)",
    "704x400 (SD widescreen MOD16)",
    "1024x576 (SuperPAL widescreen)",
    "1280x720 (HD 720p)",
    "1920x1080 (HD 1080p)",
    "3840x2160 (4K)",
    "1080x1920 (HD 1080p vertical)",
];
const FPS_CHOICES: [&str; 9] = [
    "23.976",
    "24",
    "25",
    "29.97",
    "30",
    "60",
    "24000/1001",
    "30000/1001",
    "60000/1001",
];
const DEFAULT_COLOUR: &str = "&HFEA32F&";
const WIDTH_RANGE: (i64, i64) = (300, 100_000);
const HEIGHT_RANGE: (i64, i64) = (200, 100_000);

fn resolution_size(text: &str) -> Option<(i64, i64)> {
    let head = text.split(' ').next()?;
    let (w, h) = head.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn duration_ms(text: &str) -> Option<i32> {
    let t = text.trim();
    let (clock, centis) = match t.find(['.', ',']) {
        Some(at) => (&t[..at], Some(&t[at + 1..])),
        None => (t, None),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let [h, m, s] = parts.as_slice() else {
        return None;
    };
    let digits = |v: &str, max: usize| {
        (!v.is_empty() && v.len() <= max && v.bytes().all(|b| b.is_ascii_digit()))
            .then(|| v.parse::<i64>().ok())
            .flatten()
    };
    let h = digits(h, 9)?;
    let m = digits(m, 2)?;
    let s = digits(s, 2)?;
    let cs = match centis {
        None => 0,
        Some(c) => digits(c, 2)? * if c.len() == 1 { 10 } else { 1 },
    };
    i32::try_from(((h * 60 + m) * 60 + s) * 1000 + cs * 10).ok()
}

fn ass_rgb(text: &str) -> Option<(u8, u8, u8)> {
    let t = text.trim();
    let hex = t.strip_prefix("&H").or_else(|| t.strip_prefix("&h"))?;
    let hex = hex.strip_suffix('&').unwrap_or(hex);
    if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let tail = &hex[hex.len() - 6..];
    let byte = |at: usize| u8::from_str_radix(&tail[at..at + 2], 16).ok();
    Some((byte(4)?, byte(2)?, byte(0)?))
}

pub(crate) struct DummyVideoWindow {
    open_focus: FocusHandle,
    main_window: AnyWindowHandle,
    width: Entity<SpinBox>,
    height: Entity<SpinBox>,
    colour: Entity<InputState>,
    colour_before: SharedString,
    pattern: bool,
    fps: Entity<InputState>,
    duration: Entity<InputState>,
    swatch: Rc<Cell<Bounds<Pixels>>>,
    picker: Option<(Entity<ColourPopover>, Subscription)>,
    refused: Option<SharedString>,
    _changes: Vec<Subscription>,
}

impl DummyVideoWindow {
    fn new(main_window: AnyWindowHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut changes = Vec::new();
        let mut size_box = |value: i64, range: (i64, i64), name: &str, cx: &mut Context<Self>| {
            let name = tr(cx, name);
            let spin = cx.new(|cx| {
                let mut spin = SpinBox::new(value, range.0, range.1, window, cx);
                spin.set_aria_label(name, cx);
                spin
            });
            changes.push(cx.subscribe(&spin, |_, _, _: &SpinBoxEvent, cx| cx.notify()));
            spin
        };
        let width = size_box(1920, WIDTH_RANGE, "video-width", cx);
        let height = size_box(1080, HEIGHT_RANGE, "video-height", cx);
        let (colour, colour_changes) = text_input(DEFAULT_COLOUR, window, cx);
        let (fps, fps_changes) = text_input(FPS_CHOICES[0], window, cx);
        let (duration, duration_changes) = text_input("0:25:00.00", window, cx);
        changes.extend([colour_changes, fps_changes, duration_changes]);
        accept_only(&fps, |c| c.is_ascii_digit() || matches!(c, '.' | '/'), cx);
        Self {
            open_focus: cx.focus_handle().tab_stop(true),
            main_window,
            width,
            height,
            colour,
            colour_before: SharedString::from(DEFAULT_COLOUR),
            pattern: false,
            fps,
            duration,
            swatch: Rc::default(),
            picker: None,
            refused: None,
            _changes: changes,
        }
    }

    fn preset(&self, cx: &App) -> Option<usize> {
        let size = (self.width.read(cx).value(), self.height.read(cx).value());
        RESOLUTIONS
            .iter()
            .position(|r| resolution_size(r) == Some(size))
    }

    fn duration_ms(&self, cx: &App) -> Option<i32> {
        duration_ms(&self.duration.read(cx).value())
    }

    fn frames(&self, cx: &App) -> Option<i32> {
        let duration = self.duration_ms(cx).unwrap_or(0).max(0);
        dummy_video_frames(&self.fps.read(cx).value(), duration).ok()
    }

    fn duration_to_open(&self, cx: &App) -> Option<i32> {
        self.frames(cx).filter(|&frames| frames >= 1)?;
        self.duration_ms(cx)
    }

    fn rgb(&self, cx: &App) -> (u8, u8, u8) {
        ass_rgb(&self.colour.read(cx).value())
            .or_else(|| ass_rgb(DEFAULT_COLOUR))
            .unwrap_or_default()
    }

    fn open_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for size in [&self.width, &self.height] {
            size.update(cx, |size, cx| size.commit(window, cx));
        }
        let Some(duration) = self.duration_to_open(cx) else {
            return;
        };
        let (r, g, b) = self.rgb(cx);
        let pixels = |size: &Entity<SpinBox>| size.read(cx).value() as i32;
        let text = dummy_video_text(
            &self.fps.read(cx).value(),
            duration,
            pixels(&self.width),
            pixels(&self.height),
            r,
            g,
            b,
            self.pattern,
        );
        let Ok(text) = text else {
            self.refused = Some(tr(cx, "video-invalid-fps-value"));
            cx.notify();
            return;
        };
        open_dummy(&text, self.main_window, cx);
        if let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
            handle.accept(cx);
        }
    }

    fn set_colour(&self, colour: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let colour = colour.into();
        self.colour
            .update(cx, |input, cx| input.set_value(colour, window, cx));
    }

    fn picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<ColourPopover>> {
        if let Some((picker, _)) = &self.picker {
            return Some(picker.clone());
        }
        let i18n = cx.try_global::<I18nHandle>()?.0.clone();
        let settings = cx.try_global::<SettingsHandle>()?.0.clone();
        let picker = cx.new(|cx| ColourPopover::installed(i18n, settings, WindowId(0), cx));
        let picks = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &ColourPopoverEvent, window, cx| {
                match event {
                    ColourPopoverEvent::Preview(c) | ColourPopoverEvent::Accept(c) => {
                        this.set_colour(ass_colour_text(*c, false, false), window, cx);
                    }
                    ColourPopoverEvent::Cancel => {
                        this.set_colour(this.colour_before.clone(), window, cx);
                    }
                    ColourPopoverEvent::Clear | ColourPopoverEvent::StartScreenSample => {}
                }
                cx.notify();
            },
        );
        self.picker = Some((picker.clone(), picks));
        Some(picker)
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker(window, cx) else {
            return;
        };
        if let Some(c) = picker.update(cx, |picker, cx| picker.accept_for_reopen(cx)) {
            self.set_colour(ass_colour_text(c, false, false), window, cx);
        }
        self.colour_before = self.colour.read(cx).value();
        let (r, g, b) = self.rgb(cx);
        let options = ColourPickerOptions {
            title: tr(cx, "video-colour-afb30090"),
            has_alpha: false,
            anchor: Some(self.swatch.get()),
            ..Default::default()
        };
        picker.update(cx, |picker, cx| {
            picker.open_with(TagColour::rgb(r, g, b), options, cx);
        });
        cx.notify();
    }

    fn resolution_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let preset = self.preset(cx);
        let (width, height) = (self.width.clone(), self.height.clone());
        let mut presets = ComboBox::new(
            "dummy-resolution",
            RESOLUTIONS.map(SharedString::from).to_vec(),
            preset,
        )
        .aria_label(tr(cx, "video-video-resolution"))
        .on_select(move |index, window, cx| {
            if let Some((w, h)) = resolution_size(RESOLUTIONS[index]) {
                width.update(cx, |spin, cx| spin.set_value(w, window, cx));
                height.update(cx, |spin, cx| spin.set_value(h, window, cx));
            }
        });
        if preset.is_none() {
            presets = presets.display_text(tr(cx, "video-custom"));
        }
        let size = |spin: &Entity<SpinBox>| div().w(px(120.0)).flex_none().child(spin.clone());
        let times = note("×", ControlColours::active(cx).muted);
        column(6.0, dir)
            .child(div().w_full().child(presets))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(size(&self.width))
                    .child(times)
                    .child(size(&self.height)),
            )
            .into_any_element()
    }

    fn swatch(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colours = ControlColours::active(cx);
        let name = tr(cx, "video-choose-the-colour");
        let open = cx.listener(|this, _: &ClickEvent, window, cx| this.open_picker(window, cx));
        let (button, focused) = drawn_button("dummy-colour-swatch", name.clone(), open, window, cx);
        let outline = if focused {
            colours.focus
        } else {
            colours.control
        };
        let shown = ass_rgb(&self.colour.read(cx).value());
        let bounds = Rc::clone(&self.swatch);
        let swatch = button
            .relative()
            .child(
                canvas(move |at, _, _| bounds.set(at), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .w(px(32.0))
            .h(px(24.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(rgba(outline))
            .when_some(shown, |swatch, (r, g, b)| {
                swatch.bg(rgba(hikari_theme::Colour::from_rgba(r, g, b, 255)))
            });
        with_tooltip(swatch, Some(name))
    }

    fn colour_field(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let dir = program_direction(cx);
        let view = cx.weak_entity();
        let text = monospace_field("dummy-colour", &self.colour, cx)
            .aria_label(tr(cx, "video-colour-afb30090"));
        let pattern = CheckBox::new("dummy-pattern", tr(cx, "video-checkerboard-pattern"))
            .checked(self.pattern)
            .on_toggle(move |checked, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.pattern = checked;
                    cx.notify();
                });
            });
        column(6.0, dir)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(6.0))
                    .child(self.swatch(window, cx))
                    .child(div().w(px(112.0)).child(text))
                    .children(self.picker.as_ref().map(|(picker, _)| picker.clone())),
            )
            .child(pattern)
            .into_any_element()
    }

    fn fps_field(&self, cx: &App) -> AnyElement {
        let problem = self
            .frames(cx)
            .is_none()
            .then(|| tr(cx, "video-must-be-from-15-to"));
        let choices = FPS_CHOICES.map(SharedString::from).to_vec();
        let combo = EditableComboBox::new("dummy-fps", &self.fps, choices)
            .aria_label(tr(cx, "video-frames-per-second"))
            .aria_description(problem.clone().unwrap_or_default());
        let danger = ControlColours::active(cx).danger;
        column(6.0, program_direction(cx))
            .child(div().w(px(112.0)).child(combo))
            .children(problem.map(|problem| note(problem, danger)))
            .into_any_element()
    }

    fn duration_field(&self, cx: &App) -> AnyElement {
        let colours = ControlColours::active(cx);
        let said = match (self.duration_ms(cx), self.frames(cx)) {
            (None, _) => Some((tr(cx, "video-type-a-time-such-as"), colours.danger)),
            (Some(_), None) => None,
            (Some(_), Some(frames)) => {
                let frames = FluentValue::from(frames.max(0));
                let count = tr_args(cx, "video-this-gives-frames", &[("arg1", frames)]);
                Some((count.into(), colours.muted))
            }
        };
        let field = monospace_field("dummy-duration", &self.duration, cx)
            .aria_label(tr(cx, "video-duration"))
            .aria_description(
                said.as_ref()
                    .map(|(text, _)| text.clone())
                    .unwrap_or_default(),
            );
        let refused = self.refused.clone().map(|text| (text, colours.danger));
        column(6.0, program_direction(cx))
            .child(div().w(px(112.0)).child(field))
            .children(
                said.into_iter()
                    .chain(refused)
                    .map(|(text, colour)| note(text, colour)),
            )
            .into_any_element()
    }
}

impl Focusable for DummyVideoWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.open_focus.clone()
    }
}

impl AppDialog for DummyVideoWindow {
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picking = self
            .picker
            .as_ref()
            .is_some_and(|(picker, _)| picker.read(cx).is_open());
        if !picking {
            self.open_video(window, cx);
        }
    }
}

impl Render for DummyVideoWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = [
            (tr(cx, "video-video-resolution"), self.resolution_field(cx)),
            (
                tr(cx, "video-colour-afb30090"),
                self.colour_field(window, cx),
            ),
            (tr(cx, "video-frames-per-second"), self.fps_field(cx)),
            (tr(cx, "video-duration"), self.duration_field(cx)),
        ];
        form(rows, cx)
    }
}

impl DialogContent for DummyVideoWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_open = self.duration_to_open(cx).is_some();
        let open = push_button("dummy-video-open", tr(cx, "video-open"), true, can_open)
            .track_focus(&self.open_focus)
            .on_click(cx.listener(|this, _, window, cx| this.open_video(window, cx)));
        let cancel = push_button("dummy-video-cancel", tr(cx, "video-cancel"), false, true)
            .on_click(|_, _, cx| {
                if let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
                    handle.reject(cx);
                }
            });
        footer_buttons(vec![
            (FooterRole::Accept, open.into_any_element()),
            (FooterRole::Reject, cancel.into_any_element()),
        ])
    }
}

fn open_dummy(text: &str, main_window: AnyWindowHandle, cx: &mut App) {
    open_video(PathBuf::from(text), cx);
    show_video_panel(main_window, cx);
}

pub(super) fn show_video_panel(main_window: AnyWindowHandle, cx: &mut App) {
    if let Some(dock) = crate::audio_wiring::main_dock(cx) {
        let _ = main_window.update(cx, |_, window, cx| {
            ensure_video_panel_visible(&dock, window, cx)
        });
    }
}

pub(crate) fn open_dummy_video(window: &Window, cx: &mut App) {
    let main_window = window.window_handle();
    let mut spec = DialogWindowSpec::titled(DIALOG_ID, "video-open-dummy-video");
    spec.modality = Modality::Window;
    spec.resizable = false;
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| DummyVideoWindow::new(main_window, window, cx)),
        cx,
    );
}
