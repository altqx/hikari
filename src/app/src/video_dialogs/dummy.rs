use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle,
    Focusable as _, Global, IntoElement, KeyDownEvent, Render, SharedString, Subscription, Window,
    anchored, deferred, div, prelude::*, px,
};
use hikari_editor::{
    ColourPopover, ColourPopoverEvent, FallbackScreenSamplerBackend, ScreenSamplerFactoryGlobal,
};
use hikari_editor_core::TagColour;
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle, Modality, SettingsHandle,
    open_dialog_window,
};
use hikari_theme::ThemeMetrics;
use hikari_video::sources::{DummyVideoDecoder, dummy_video_frames, dummy_video_text};

use super::kit::{
    DialogHandle, Palette, TextKey, check_box, chevron_pointing, combo_box, editable_combo,
    form_row, note, popup_list, push_button, text_box, text_key, tr, tr_args,
};
use crate::video_wiring::{LiveVideoHandle, ensure_video_panel_visible, sync_media_timeline};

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
const WIDTH_RANGE: (i32, i32) = (300, 100_000);
const HEIGHT_RANGE: (i32, i32) = (200, 100_000);
const LABEL_WIDTH: f32 = 128.0;

fn resolution_size(text: &str) -> Option<(i32, i32)> {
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

fn ass_text(r: u8, g: u8, b: u8) -> String {
    format!("&H{b:02X}{g:02X}{r:02X}&")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Width,
    Height,
    Colour,
    Fps,
    Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Resolution,
    Fps,
}

struct OpenDummyVideo(DialogWindowHandle);

impl Global for OpenDummyVideo {}

pub(crate) struct DummyVideoWindow {
    focus: FocusHandle,
    open_focus: FocusHandle,
    handle: DialogHandle,
    main_window: AnyWindowHandle,
    width: String,
    height: String,
    colour: String,
    colour_before: String,
    pattern: bool,
    fps: String,
    duration: String,
    field: Option<Field>,
    menu: Option<Menu>,
    picker: Option<Entity<ColourPopover>>,
    _picker_events: Option<Subscription>,
    refused: Option<String>,
}

impl DummyVideoWindow {
    fn new(main_window: AnyWindowHandle, handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            open_focus: cx.focus_handle().tab_stop(true),
            handle,
            main_window,
            width: "1920".to_owned(),
            height: "1080".to_owned(),
            colour: DEFAULT_COLOUR.to_owned(),
            colour_before: DEFAULT_COLOUR.to_owned(),
            pattern: false,
            fps: FPS_CHOICES[0].to_owned(),
            duration: "0:25:00.00".to_owned(),
            field: None,
            menu: None,
            picker: None,
            _picker_events: None,
            refused: None,
        }
    }

    fn accept(&self, cx: &mut App) {
        if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn reject(&self, cx: &mut App) {
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn size_value(text: &str, range: (i32, i32)) -> i32 {
        text.parse::<i32>()
            .unwrap_or(range.0)
            .clamp(range.0, range.1)
    }

    fn width_value(&self) -> i32 {
        Self::size_value(&self.width, WIDTH_RANGE)
    }

    fn height_value(&self) -> i32 {
        Self::size_value(&self.height, HEIGHT_RANGE)
    }

    fn preset(&self) -> Option<usize> {
        let size = (self.width_value(), self.height_value());
        RESOLUTIONS
            .iter()
            .position(|r| resolution_size(r) == Some(size))
    }

    fn frames(&self) -> Option<i32> {
        dummy_video_frames(&self.fps, duration_ms(&self.duration).unwrap_or(0).max(0)).ok()
    }

    fn commit_field(&mut self) {
        match self.field {
            Some(Field::Width) => self.width = self.width_value().to_string(),
            Some(Field::Height) => self.height = self.height_value().to_string(),
            _ => {}
        }
    }

    fn set_field(&mut self, field: Option<Field>, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_field();
        self.field = field;
        self.menu = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn step(&mut self, field: Field, dir: i32, cx: &mut Context<Self>) {
        self.commit_field();
        match field {
            Field::Width => {
                self.width = (self.width_value() + dir)
                    .clamp(WIDTH_RANGE.0, WIDTH_RANGE.1)
                    .to_string()
            }
            Field::Height => {
                self.height = (self.height_value() + dir)
                    .clamp(HEIGHT_RANGE.0, HEIGHT_RANGE.1)
                    .to_string()
            }
            _ => {}
        }
        cx.notify();
    }

    fn open_video(&mut self, cx: &mut Context<Self>) {
        self.commit_field();
        let Some(duration) = duration_ms(&self.duration) else {
            return;
        };
        if self.frames().is_none() {
            return;
        }
        let (r, g, b) = ass_rgb(&self.colour)
            .or_else(|| ass_rgb(DEFAULT_COLOUR))
            .unwrap_or_default();
        let text = match dummy_video_text(
            &self.fps,
            duration.max(0),
            self.width_value(),
            self.height_value(),
            r,
            g,
            b,
            self.pattern,
        ) {
            Ok(text) => text,
            Err(_) => {
                self.refused = Some(tr(cx, "video-invalid-fps-value").to_string());
                cx.notify();
                return;
            }
        };
        let opened = open_dummy(&text, self.main_window, cx);
        if opened {
            self.accept(cx);
        } else {
            self.refused = Some(tr(cx, "video-invalid-fps-value").to_string());
            cx.notify();
        }
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(i18n), Some(settings)) = (
            cx.try_global::<I18nHandle>().map(|h| h.0.clone()),
            cx.try_global::<SettingsHandle>().map(|h| h.0.clone()),
        ) else {
            return;
        };
        let picker = match &self.picker {
            Some(p) => p.clone(),
            None => {
                let backend = cx
                    .try_global::<ScreenSamplerFactoryGlobal>()
                    .map(|factory| (factory.0)())
                    .unwrap_or_else(|| Box::new(FallbackScreenSamplerBackend::from_env()));
                let picker = cx.new(|cx| {
                    ColourPopover::new_with_backend(i18n, settings, WindowId(0), backend, cx)
                });
                self._picker_events = Some(cx.subscribe_in(
                    &picker,
                    window,
                    |this, _, event: &ColourPopoverEvent, _, cx| {
                        match event {
                            ColourPopoverEvent::Preview(c) | ColourPopoverEvent::Accept(c) => {
                                this.colour = ass_text(c.r, c.g, c.b);
                            }
                            ColourPopoverEvent::Cancel => {
                                this.colour = this.colour_before.clone();
                            }
                            ColourPopoverEvent::StartScreenSample => {}
                        }
                        cx.notify();
                    },
                ));
                self.picker = Some(picker.clone());
                picker
            }
        };
        self.colour_before = self.colour.clone();
        let (r, g, b) = ass_rgb(&self.colour)
            .or_else(|| ass_rgb(DEFAULT_COLOUR))
            .unwrap_or_default();
        picker.update(cx, |pop, cx| pop.open_for(1, TagColour::rgb(r, g, b), cx));
        let focus = picker.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.menu = None;
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.as_ref().is_some_and(|p| p.read(cx).is_open()) {
            return;
        }
        let key = text_key(ev);
        match (key, self.field) {
            (TextKey::Escape, _) if self.menu.is_some() => {
                self.menu = None;
                cx.stop_propagation();
            }
            (TextKey::Escape | TextKey::Enter, _) => return,
            (TextKey::Tab, _) => {
                self.commit_field();
                self.field = Some(match self.field {
                    Some(Field::Width) => Field::Height,
                    Some(Field::Height) => Field::Colour,
                    Some(Field::Colour) => Field::Fps,
                    Some(Field::Fps) => Field::Duration,
                    Some(Field::Duration) | None => Field::Width,
                });
                cx.stop_propagation();
            }
            (TextKey::Backspace, Some(field)) => {
                self.text_mut(field).pop();
                cx.stop_propagation();
            }
            (TextKey::Insert(text), Some(field)) => {
                let allowed = |c: char| match field {
                    Field::Width | Field::Height => c.is_ascii_digit(),
                    Field::Fps => c.is_ascii_digit() || c == '.' || c == '/',
                    Field::Colour | Field::Duration => true,
                };
                let target = self.text_mut(field);
                target.extend(text.chars().filter(|c| allowed(*c)));
                cx.stop_propagation();
            }
            _ => match ev.keystroke.key.as_str() {
                "up" if matches!(self.field, Some(Field::Width | Field::Height)) => {
                    if let Some(f) = self.field {
                        self.step(f, 1, cx);
                    }
                    cx.stop_propagation();
                }
                "down" if matches!(self.field, Some(Field::Width | Field::Height)) => {
                    if let Some(f) = self.field {
                        self.step(f, -1, cx);
                    }
                    cx.stop_propagation();
                }
                _ => return,
            },
        }
        cx.notify();
    }

    fn text_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Width => &mut self.width,
            Field::Height => &mut self.height,
            Field::Colour => &mut self.colour,
            Field::Fps => &mut self.fps,
            Field::Duration => &mut self.duration,
        }
    }

    fn field_click(
        &self,
        field: Field,
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let entity = cx.entity().downgrade();
        move |_, window, cx| {
            if let Some(this) = entity.upgrade() {
                this.update(cx, |this, cx| this.set_field(Some(field), window, cx));
            }
        }
    }

    fn spin(
        &self,
        field: Field,
        id: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self.field == Some(field);
        let raw = match field {
            Field::Width => &self.width,
            _ => &self.height,
        };
        let shown = if focused {
            raw.clone()
        } else {
            raw.parse::<i32>().unwrap_or(0).to_string()
        };
        let text = p.text;
        let arrow = |dir: i32, ix: usize, cx: &mut Context<Self>| {
            div()
                .id((id, ix))
                .w_full()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(chevron_pointing(text, dir > 0))
                .on_click(cx.listener(move |this, _, _, cx| this.step(field, dir, cx)))
        };
        div()
            .h(px(24.0))
            .w(px(120.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if focused { p.accent } else { p.control })
            .bg(p.field)
            .child(
                div()
                    .id((id, 2usize))
                    .flex_1()
                    .px(px(6.0))
                    .cursor_text()
                    .flex()
                    .justify_center()
                    .child(SharedString::from(shown))
                    .child(
                        div()
                            .text_color(p.accent)
                            .child(if focused { "|" } else { "" }),
                    )
                    .on_click(self.field_click(field, cx)),
            )
            .child(
                div()
                    .w(px(16.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(arrow(1, 1, cx))
                    .child(arrow(-1, 0, cx)),
            )
            .into_any_element()
    }
}

impl Render for DummyVideoWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let preset = self.preset();
        let duration = duration_ms(&self.duration);
        let frames = self.frames();

        let resolution_text = preset
            .map(|ix| SharedString::from(RESOLUTIONS[ix]))
            .unwrap_or_else(|| tr(cx, "video-custom"));
        let mut resolution = div().relative().w_full().child(
            combo_box(
                "dummy-resolution",
                resolution_text,
                260.0,
                self.menu == Some(Menu::Resolution),
                &p,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.set_field(None, window, cx);
                this.menu = Some(Menu::Resolution);
            })),
        );
        if self.menu == Some(Menu::Resolution) {
            let entries: Vec<String> = RESOLUTIONS.iter().map(|s| (*s).to_owned()).collect();
            resolution =
                resolution.child(div().absolute().top(px(26.0)).left_0().child(popup_list(
                    "dummy-resolution-list",
                    None,
                    260.0,
                    &entries,
                    preset,
                    &p,
                    cx,
                    |this: &mut Self, picked, _, cx| {
                        if let Some((w, h)) = picked.and_then(|ix| resolution_size(RESOLUTIONS[ix]))
                        {
                            this.width = w.to_string();
                            this.height = h.to_string();
                        }
                        this.menu = None;
                        cx.notify();
                    },
                )));
        }
        let sizes = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(self.spin(Field::Width, "dummy-width", &p, cx))
            .child(div().text_color(p.muted).child("×"))
            .child(self.spin(Field::Height, "dummy-height", &p, cx));
        let resolution_col = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(resolution)
            .child(sizes);

        let swatch_colour = ass_rgb(&self.colour)
            .map(|(r, g, b)| gpui::rgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)));
        let picker_open = self
            .picker
            .as_ref()
            .is_some_and(|pop| pop.read(cx).is_open());
        let mut swatch = div()
            .id("dummy-colour-swatch")
            .relative()
            .w(px(32.0))
            .h(px(24.0))
            .rounded(px(2.0))
            .border_1()
            .border_color(p.control)
            .cursor_pointer()
            .tooltip({
                let tip = tr(cx, "video-choose-the-colour");
                move |_, cx| cx.new(|_| super::kit::Tip(tip.clone())).into()
            })
            .on_click(cx.listener(|this, _, window, cx| this.open_picker(window, cx)));
        if let Some(c) = swatch_colour {
            swatch = swatch.bg(c);
        }
        let mut colour_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(swatch)
            .child(
                text_box(
                    "dummy-colour",
                    &self.colour,
                    112.0,
                    self.field == Some(Field::Colour),
                    true,
                    &p,
                )
                .on_click(self.field_click(Field::Colour, cx)),
            );
        if picker_open && let Some(picker) = &self.picker {
            let pop = picker.clone();
            colour_row = colour_row.child(
                deferred(
                    anchored().snap_to_window_with_margin(px(4.0)).child(
                        div()
                            .id("dummy-colour-popover")
                            .occlude()
                            .mt(px(28.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(p.line)
                            .bg(p.panel)
                            .shadow_md()
                            .child(picker.clone())
                            .on_key_down(|ev: &KeyDownEvent, _, cx| {
                                if matches!(ev.keystroke.key.as_str(), "escape" | "enter") {
                                    cx.stop_propagation();
                                }
                            })
                            .on_mouse_down_out(move |_, _, cx| {
                                pop.update(cx, |pop, cx| pop.accept(cx));
                            }),
                    ),
                )
                .with_priority(2),
            );
        }
        let colour_col = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(colour_row)
            .child(
                check_box(
                    "dummy-pattern",
                    tr(cx, "video-checkerboard-pattern"),
                    self.pattern,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pattern = !this.pattern;
                    cx.notify();
                })),
            );

        let fps_entity = cx.entity().downgrade();
        let fps_combo = editable_combo(
            "dummy-fps",
            &self.fps,
            112.0,
            self.field == Some(Field::Fps),
            self.menu == Some(Menu::Fps),
            &p,
            self.field_click(Field::Fps, cx),
            move |_, window, cx| {
                if let Some(this) = fps_entity.upgrade() {
                    this.update(cx, |this, cx| {
                        this.set_field(Some(Field::Fps), window, cx);
                        this.menu = Some(Menu::Fps);
                    });
                }
            },
        );
        let mut fps_wrap = div().relative().child(fps_combo);
        if self.menu == Some(Menu::Fps) {
            let entries: Vec<String> = FPS_CHOICES.iter().map(|s| (*s).to_owned()).collect();
            let current = FPS_CHOICES.iter().position(|s| *s == self.fps);
            fps_wrap = fps_wrap.child(div().absolute().top(px(26.0)).left_0().child(popup_list(
                "dummy-fps-list",
                None,
                112.0,
                &entries,
                current,
                &p,
                cx,
                |this: &mut Self, picked, _, cx| {
                    if let Some(ix) = picked {
                        this.fps = FPS_CHOICES[ix].to_owned();
                    }
                    this.menu = None;
                    cx.notify();
                },
            )));
        }
        let mut fps_col = div().flex().flex_col().gap(px(6.0)).child(fps_wrap);
        if frames.is_none() {
            fps_col = fps_col.child(note(tr(cx, "video-must-be-from-15-to"), p.danger));
        }

        let mut duration_col = div().flex().flex_col().gap(px(6.0)).child(
            text_box(
                "dummy-duration",
                &self.duration,
                112.0,
                self.field == Some(Field::Duration),
                true,
                &p,
            )
            .font_family("monospace")
            .on_click(self.field_click(Field::Duration, cx)),
        );
        if duration.is_none() {
            duration_col = duration_col.child(note(tr(cx, "video-type-a-time-such-as"), p.danger));
        }
        if let (Some(frames), Some(_)) = (frames, duration) {
            duration_col = duration_col.child(note(
                tr_args(
                    cx,
                    "video-this-gives-frames",
                    &[("arg1", FluentValue::from(frames.max(0)))],
                ),
                p.muted,
            ));
        }
        if let Some(refused) = &self.refused {
            duration_col = duration_col.child(note(refused.clone(), p.danger));
        }

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(form_row(
                tr(cx, "video-video-resolution"),
                LABEL_WIDTH,
                resolution_col,
            ))
            .child(form_row(
                tr(cx, "video-colour-afb30090"),
                LABEL_WIDTH,
                colour_col,
            ))
            .child(form_row(
                tr(cx, "video-frames-per-second"),
                LABEL_WIDTH,
                fps_col,
            ))
            .child(form_row(
                tr(cx, "video-duration"),
                LABEL_WIDTH,
                duration_col,
            ))
    }
}

impl DialogContent for DummyVideoWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let can_open = self.frames().is_some() && duration_ms(&self.duration).is_some();
        let mut open = push_button("dummy-video-open", tr(cx, "video-open"), true, can_open, &p)
            .track_focus(&self.open_focus);
        if can_open {
            open = open.on_click(cx.listener(|this, _, _, cx| this.open_video(cx)));
        }
        let cancel = push_button(
            "dummy-video-cancel",
            tr(cx, "video-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![open.into_any_element(), cancel.into_any_element()]
    }
}

fn open_dummy(text: &str, main_window: AnyWindowHandle, cx: &mut App) -> bool {
    let Some(live) = cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0)) else {
        return false;
    };
    let Ok(decoder) = DummyVideoDecoder::from_spec(text) else {
        return false;
    };
    if live
        .open_decoder(Box::new(decoder), text.to_owned(), Instant::now())
        .is_err()
    {
        return false;
    }
    sync_media_timeline(&live, cx);
    if let Some(dock) = crate::audio_wiring::main_dock(cx) {
        let _ = main_window.update(cx, |_, window, cx| {
            ensure_video_panel_visible(&dock, window, cx)
        });
    }
    true
}

pub(crate) fn open_dummy_video(window: &mut Window, cx: &mut App) -> bool {
    if let Some(open) = cx.try_global::<OpenDummyVideo>().map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let main_window = window.window_handle();
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| DummyVideoWindow::new(main_window, handle.clone(), cx));
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new("dummyVideo", tr(cx, "video-open-dummy-video"));
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).open_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.open_video(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.set_global(OpenDummyVideo(opened));
    true
}
