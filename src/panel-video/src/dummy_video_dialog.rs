use std::sync::Arc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Render, SharedString, Styled as _,
    VideoColorMatrix, VideoColorRange, VideoFrameData, VideoPixelFormat, VideoPlane, Window, div,
    px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba};
use hikari_video::sources::{
    DummyVideo, Ratio, dummy_video_drawn_size, dummy_video_frame_ms, dummy_video_frames,
    dummy_video_text, length_text, parse_dummy_frame_rate, parse_dummy_video, rate_decimal,
};

use crate::source::{DummyVideoFrameSource, VideoSourceMeta};

/// Preset frame rates listed in the Dummy Video dialog combo box.
pub const DUMMY_FPS_PRESETS: &[&str] = &[
    "24000/1001",
    "23.976",
    "24",
    "25",
    "30000/1001",
    "29.97",
    "30",
    "50",
    "60",
];

/// Interactive input fields in [`DummyVideoDialogView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DummyVideoField {
    Fps,
    Width,
    Height,
    Duration,
    Colour,
}

/// Formatted read-only metadata displayed by the Video Details dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDetailsModel {
    pub title: String,
    pub file: String,
    pub resolution: String,
    pub frame_rate: String,
    pub length: String,
    pub colour_space: String,
    pub matrix: String,
}

impl VideoDetailsModel {
    /// Formats Video Details fields for an open [`DummyVideo`].
    pub fn from_dummy(video: &DummyVideo, i18n: &I18n) -> Self {
        let gcd = gcd_i32(video.width.max(1), video.height.max(1));
        let ar_w = video.width / gcd;
        let ar_h = video.height / gcd;
        let resolution = format!("{} × {} ({ar_w}:{ar_h})", video.width, video.height);
        let frame_rate = if video.rate.exact() {
            let decimal =
                rate_decimal(Ratio::reduced(video.rate.numerator, video.rate.denominator));
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(decimal));
            args.set("arg2", FluentValue::from(video.rate.numerator));
            args.set("arg3", FluentValue::from(video.rate.denominator));
            i18n.format("video-fps-64e0dd4f", &args)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(format!("{:.3}", video.rate.fps)));
            i18n.format("video-fps-3fca797e", &args)
        };
        let last_ms = dummy_video_frame_ms(video, video.frames.saturating_sub(1).max(0));
        let mut length_args = FluentArgs::new();
        length_args.set("count", FluentValue::from(i64::from(video.frames)));
        length_args.set("arg1", FluentValue::from(length_text(last_ms)));
        let length = i18n.format("video-frames", &length_args);
        let matrix_code = if video.width >= 1280 || video.height >= 720 {
            "BT.709"
        } else {
            "BT.601"
        };
        let mut pair_args = FluentArgs::new();
        pair_args.set("arg1", FluentValue::from(matrix_code));
        pair_args.set(
            "arg2",
            FluentValue::from(i18n.get("video-tv-range").into_owned()),
        );
        let matrix_pair = i18n.format("video-text-a28104fe", &pair_args);
        let mut matrix_args = FluentArgs::new();
        matrix_args.set("arg1", FluentValue::from(matrix_pair));
        let matrix = i18n.format("video-not-tagged-guessed-from-the", &matrix_args);
        let mut colour_args = FluentArgs::new();
        colour_args.set("arg1", FluentValue::from(8i64));
        let colour_space = i18n.format("video-rgb-bit", &colour_args);
        Self {
            title: i18n.get("video-video-details").into_owned(),
            file: i18n.get("video-dummy-video").into_owned(),
            resolution,
            frame_rate,
            length,
            colour_space,
            matrix,
        }
    }
}

fn gcd_i32(mut a: i32, mut b: i32) -> i32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

/// Parses a duration string (`H:MM:SS.cc`, `M:SS.cc`, or `M:SS`) into milliseconds.
pub fn parse_duration_ms(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let (hours, minutes, sec_part) = if parts.len() == 3 {
        let h: i64 = parts[0].parse().ok()?;
        let m: i64 = parts[1].parse().ok()?;
        (h, m, parts[2])
    } else {
        let m: i64 = parts[0].parse().ok()?;
        (0, m, parts[1])
    };
    if hours < 0 || !(0..60).contains(&minutes) {
        return None;
    }
    let (secs, cs) = if let Some((s, frac)) = sec_part.split_once('.') {
        let s_val: i64 = s.parse().ok()?;
        if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let frac_ms: i64 = match frac.len() {
            1 => frac.parse::<i64>().ok()? * 100,
            2 => frac.parse::<i64>().ok()? * 10,
            3 => frac.parse::<i64>().ok()?,
            _ => return None,
        };
        (s_val, frac_ms)
    } else {
        (sec_part.parse::<i64>().ok()?, 0)
    };
    if !(0..60).contains(&secs) {
        return None;
    }
    let total = hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?
        .checked_add(secs.checked_mul(1_000)?)?
        .checked_add(cs)?;
    i32::try_from(total).ok().filter(|&v| v > 0)
}

/// Formats an RGB triple as an ASS hex colour literal (`&HBBGGRR&`).
pub fn format_ass_rgb(rgb: (u8, u8, u8)) -> String {
    format!("&H{:02X}{:02X}{:02X}&", rgb.2, rgb.1, rgb.0)
}

/// Event emitted when [`DummyVideoDialogView`] accepts or cancels.
#[derive(Clone, Debug, PartialEq)]
pub enum DummyVideoDialogEvent {
    Accepted { path: String, spec: DummyVideo },
    Cancelled,
}

/// Builds a [`DummyVideoFrameSource`] for `dummy`, capping the drawn texture at
/// `DUMMY_VIDEO_DRAWN_LIMIT` (`8192`) while preserving the requested dimensions in metadata.
pub fn build_dummy_frame_source(dummy: &DummyVideo, path: String) -> Option<DummyVideoFrameSource> {
    let (drawn_w, drawn_h) = dummy_video_drawn_size(dummy);
    let (w, h) = (u32::try_from(drawn_w).ok()?, u32::try_from(drawn_h).ok()?);
    let y_bytes = usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?;
    let uv_w = w.div_ceil(2);
    let uv_h = h.div_ceil(2);
    let uv_bytes = usize::try_from(uv_w)
        .ok()?
        .checked_mul(usize::try_from(uv_h).ok()?)?;

    let (r, g, b) = (
        f64::from(dummy.red),
        f64::from(dummy.green),
        f64::from(dummy.blue),
    );
    let y_val = (16.0 + 0.257 * r + 0.504 * g + 0.098 * b)
        .round()
        .clamp(16.0, 235.0) as u8;
    let u_val = (128.0 - 0.148 * r - 0.291 * g + 0.439 * b)
        .round()
        .clamp(16.0, 240.0) as u8;
    let v_val = (128.0 + 0.439 * r - 0.368 * g - 0.071 * b)
        .round()
        .clamp(16.0, 240.0) as u8;

    let frame = Arc::new(VideoFrameData {
        format: VideoPixelFormat::Yuv420p8,
        width: w,
        height: h,
        planes: [
            Some(VideoPlane {
                bytes: vec![y_val; y_bytes],
                stride: w,
            }),
            Some(VideoPlane {
                bytes: vec![u_val; uv_bytes],
                stride: uv_w,
            }),
            Some(VideoPlane {
                bytes: vec![v_val; uv_bytes],
                stride: uv_w,
            }),
        ],
        color_matrix: if dummy.width >= 1280 || dummy.height >= 720 {
            VideoColorMatrix::Bt709
        } else {
            VideoColorMatrix::Bt601
        },
        color_range: VideoColorRange::Limited,
        generation: 1,
        upload: None,
        dirty_rect: None,
    });
    let meta = VideoSourceMeta {
        width: dummy.width,
        height: dummy.height,
        sar_num: 1,
        sar_den: 1,
        fps: dummy.rate.fps,
        frame_count: i64::from(dummy.frames),
        bit_depth: 8,
        matrix: frame.color_matrix,
        range: frame.color_range,
        path_label: path,
    };
    let source = DummyVideoFrameSource::empty();
    source.set_video_frame(meta, frame);
    Some(source)
}

/// Interactive GPUI dialog for creating a Dummy Video (`?dummy:...`).
pub struct DummyVideoDialogView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    opened: bool,
    fps_text: String,
    width_text: String,
    height_text: String,
    duration_text: String,
    rgb: (u8, u8, u8),
    checkerboard: bool,
    colour_popover_open: bool,
    focused_field: Option<DummyVideoField>,
    last_accepted: Option<(String, DummyVideo)>,
}

impl EventEmitter<DummyVideoDialogEvent> for DummyVideoDialogView {}

impl Focusable for DummyVideoDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DummyVideoDialogView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            opened: false,
            fps_text: "23.976".to_owned(),
            width_text: "1280".to_owned(),
            height_text: "720".to_owned(),
            duration_text: "0:25:00.00".to_owned(),
            rgb: (47, 163, 254),
            checkerboard: false,
            colour_popover_open: false,
            focused_field: None,
            last_accepted: None,
        }
    }

    pub fn open(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.opened = true;
        self.colour_popover_open = false;
        if let Some(win) = window {
            win.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.opened = false;
        self.colour_popover_open = false;
        self.focused_field = None;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    pub fn is_colour_popover_open(&self) -> bool {
        self.colour_popover_open
    }

    pub fn open_colour_popover(&mut self, cx: &mut Context<Self>) {
        self.colour_popover_open = true;
        cx.notify();
    }

    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8, cx: &mut Context<Self>) {
        self.rgb = (r, g, b);
        cx.notify();
    }

    pub fn rgb(&self) -> (u8, u8, u8) {
        self.rgb
    }

    pub fn colour_text(&self) -> String {
        format_ass_rgb(self.rgb)
    }

    pub fn set_checkerboard(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.checkerboard = enabled;
        cx.notify();
    }

    pub fn fps_presets(&self) -> &'static [&'static str] {
        DUMMY_FPS_PRESETS
    }

    pub fn fps_text(&self) -> &str {
        &self.fps_text
    }

    pub fn set_fps_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.fps_text = text.into();
        cx.notify();
    }

    pub fn width(&self) -> i32 {
        self.width_text.trim().parse::<i32>().unwrap_or(0)
    }

    pub fn set_width(&mut self, width: i32, cx: &mut Context<Self>) {
        self.width_text = width.max(1).to_string();
        cx.notify();
    }

    pub fn height(&self) -> i32 {
        self.height_text.trim().parse::<i32>().unwrap_or(0)
    }

    pub fn set_height(&mut self, height: i32, cx: &mut Context<Self>) {
        self.height_text = height.max(1).to_string();
        cx.notify();
    }

    pub fn set_duration_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.duration_text = text.into();
        cx.notify();
    }

    pub fn focused_field(&self) -> Option<DummyVideoField> {
        self.focused_field
    }

    /// Focuses `field` for immediate keyboard typing (e.g. after clicking a combo arrow or spin step).
    pub fn focus_field(
        &mut self,
        field: DummyVideoField,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.focused_field = Some(field);
        if let Some(win) = window {
            win.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// Clicks the FPS combo arrow and keeps the FPS edit box focused for typing.
    pub fn click_fps_arrow(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.focus_field(DummyVideoField::Fps, window, cx);
    }

    /// Clicks a step button on width (`delta` = +1 / -1) and keeps width focused for typing.
    pub fn click_width_step(
        &mut self,
        delta: i32,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let next = self.width().saturating_add(delta).max(1);
        self.width_text = next.to_string();
        self.focus_field(DummyVideoField::Width, window, cx);
    }

    /// Replaces the active field's text with `text` when `replace_first` is set, or appends it.
    pub fn type_into_focused_field(
        &mut self,
        text: &str,
        clear_first: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let target = match field {
            DummyVideoField::Fps => &mut self.fps_text,
            DummyVideoField::Width => &mut self.width_text,
            DummyVideoField::Height => &mut self.height_text,
            DummyVideoField::Duration => &mut self.duration_text,
            DummyVideoField::Colour => return false,
        };
        if clear_first {
            target.clear();
        }
        target.push_str(text);
        cx.notify();
        true
    }

    pub fn computed_frames(&self) -> Option<i32> {
        let duration_ms = parse_duration_ms(&self.duration_text)?;
        dummy_video_frames(self.fps_text.trim(), duration_ms).ok()
    }

    pub fn frames_summary(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        if let Some(frames) = self.computed_frames() {
            let mut args = FluentArgs::new();
            args.set("arg1", frames.to_string());
            let mut out = String::new();
            if i18n.format_into("video-this-gives-frames", &args, &mut out) {
                return out;
            }
        }
        if parse_dummy_frame_rate(self.fps_text.trim())
            .is_none_or(|r| !(15.0..=120.0).contains(&r.fps))
        {
            i18n.get("video-must-be-from-15-to").into_owned()
        } else {
            i18n.get("video-type-a-time-such-as").into_owned()
        }
    }

    /// Validates all fields, constructs the `?dummy:...` path, closes the dialog, and emits
    /// [`DummyVideoDialogEvent::Accepted`].
    pub fn accept(&mut self, cx: &mut Context<Self>) -> Option<(String, DummyVideo)> {
        let duration_ms = parse_duration_ms(&self.duration_text)?;
        let width = self.width();
        let height = self.height();
        if width <= 0 || height <= 0 {
            return None;
        }
        let path = dummy_video_text(
            self.fps_text.trim(),
            duration_ms,
            width,
            height,
            self.rgb.0,
            self.rgb.1,
            self.rgb.2,
            self.checkerboard,
        )
        .ok()?;
        let spec = parse_dummy_video(&path)?;
        self.opened = false;
        self.colour_popover_open = false;
        self.last_accepted = Some((path.clone(), spec));
        cx.emit(DummyVideoDialogEvent::Accepted {
            path: path.clone(),
            spec,
        });
        cx.notify();
        Some((path, spec))
    }

    pub fn last_accepted(&self) -> Option<&(String, DummyVideo)> {
        self.last_accepted.as_ref()
    }

    pub fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.opened {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => {
                if self.colour_popover_open {
                    self.colour_popover_open = false;
                    cx.notify();
                } else {
                    self.close(cx);
                    cx.emit(DummyVideoDialogEvent::Cancelled);
                }
            }
            "enter" => {
                let _ = self.accept(cx);
            }
            "backspace" => {
                if let Some(field) = self.focused_field {
                    match field {
                        DummyVideoField::Fps => {
                            self.fps_text.pop();
                        }
                        DummyVideoField::Width => {
                            self.width_text.pop();
                        }
                        DummyVideoField::Height => {
                            self.height_text.pop();
                        }
                        DummyVideoField::Duration => {
                            self.duration_text.pop();
                        }
                        DummyVideoField::Colour => {}
                    }
                    cx.notify();
                }
            }
            _ => {
                if let Some(ch) = ev.keystroke.key_char.as_deref()
                    && !ch.is_empty()
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt
                {
                    self.type_into_focused_field(ch, false, cx);
                }
            }
        }
    }
}

impl Render for DummyVideoDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.opened {
            return div().id("dummy-video-dialog-hidden");
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let i18n = self.i18n.read(cx);
        let title = SharedString::from(i18n.get("video-open-dummy-video").into_owned());
        let ok_label = SharedString::from(i18n.get("video-ok").into_owned());
        let close_label = SharedString::from(i18n.get("video-close").into_owned());
        let summary = SharedString::from(self.frames_summary(cx));

        div()
            .id("dummy-video-dialog")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_color(text)
            .child(div().child(title))
            .child(div().id("dummy-frames-summary").child(summary))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("dummy-ok-btn")
                            .px_2()
                            .py_1()
                            .bg(accent)
                            .text_color(on_accent)
                            .a11y_button(ok_label.clone())
                            .child(ok_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev: &gpui::MouseDownEvent, _window, cx| {
                                    let _ = this.accept(cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .id("dummy-cancel-btn")
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(border)
                            .a11y_button(close_label.clone())
                            .child(close_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev: &gpui::MouseDownEvent, _window, cx| {
                                    this.close(cx);
                                    cx.emit(DummyVideoDialogEvent::Cancelled);
                                }),
                            ),
                    ),
            )
            .w(px(360.0))
    }
}
