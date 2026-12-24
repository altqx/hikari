use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{Input, InputState};
use hikari_i18n::FluentValue;
use hikari_panel_video::VideoFrameSource as _;
use hikari_seams::Timecodes;
use hikari_shell::controls::{ControlColours, rgba, with_tooltip};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, LocaleDirectionExt as _,
    MediaSessionChanged, Modality, WorkspaceHandle, dialog_body, open_dialog_window,
    program_direction,
};
use hikari_theme::UiFont;
use hikari_video::frame::PixelFormat;
use hikari_video::sources::{Ratio, is_dummy_video, length_text, rate_decimal, rate_is_rounded};

use super::kit::{DialogHandle, column, push_button, tr, tr_args};
use crate::media_tabs::shown_media;
use crate::video_wiring::live_video;
use crate::window_media::{
    for_window, media_window, set_window_state, window_session, window_state,
};

#[derive(Clone, Debug, Default, PartialEq)]
struct Details {
    file: String,
    resolution: String,
    frame_rate: String,
    frame_times_from: Option<String>,
    length: String,
    colour_space: String,
    pixel_format: String,
    matrix: String,
    script_matrix: String,
}

fn standard(space: &str) -> String {
    match space {
        "709" => "BT.709".to_owned(),
        "601" => "BT.601".to_owned(),
        "240M" => "SMPTE 240M".to_owned(),
        other => other.to_owned(),
    }
}

fn matrix_text(name: &str, cx: &App) -> String {
    if name == "None" {
        return tr(cx, "video-none").to_string();
    }
    let Some((range, space)) = name.split_once('.') else {
        return name.to_owned();
    };
    let full = if range == "PC" {
        tr(cx, "video-pc-range")
    } else {
        tr(cx, "video-tv-range")
    };
    tr_args(
        cx,
        "video-text-a28104fe",
        &[
            ("arg1", FluentValue::from(standard(space))),
            ("arg2", FluentValue::from(full.to_string())),
        ],
    )
}

fn video_matrix(color_space: i32, color_range: i32, width: i32, height: i32) -> (bool, String) {
    let range = if color_range == 2 { "PC" } else { "TV" };
    let space = match color_space {
        1 => Some("709"),
        4 => Some("FCC"),
        5 | 6 => Some("601"),
        7 => Some("240M"),
        9 | 10 => Some("2020"),
        _ => None,
    };
    let tagged = space.is_some();
    let space = space.unwrap_or(if width > 1024 || height >= 600 {
        "709"
    } else {
        "601"
    });
    (tagged, format!("{range}.{space}"))
}

fn nominal_rate(frames: i64, duration_ms: i64) -> Ratio {
    if frames <= 0 || duration_ms <= 0 {
        return Ratio::default();
    }
    let fps = frames as f64 * 1000.0 / duration_ms as f64;
    let ntsc = (fps * 1.001).round();
    if ntsc > 0.0 && (ntsc / 1.001 - fps).abs() < 0.002 && (fps - fps.round()).abs() > 0.002 {
        return Ratio::reduced(ntsc as i64 * 1000, 1001);
    }
    Ratio::reduced((fps * 1000.0).round() as i64, 1000)
}

fn is_variable_rate(times: &Timecodes) -> bool {
    let Timecodes::Vfr { pts_ms, .. } = times else {
        return false;
    };
    let lengths = || pts_ms.windows(2).map(|pair| pair[1] - pair[0]);
    let longest_and_shortest = lengths().max().zip(lengths().min());
    longest_and_shortest.is_some_and(|(longest, shortest)| longest - shortest > 1)
}

fn pixel_format_parts(
    format: PixelFormat,
    depth: i32,
) -> (&'static str, Option<&'static str>, i32) {
    match format {
        PixelFormat::Bgra8 => ("bgra", None, 8),
        PixelFormat::Yuv420p8 => ("yuv420p", Some("4:2:0"), 8),
        PixelFormat::Yv12 => ("yv12", Some("4:2:0"), 8),
        PixelFormat::Nv12 => ("nv12", Some("4:2:0"), 8),
        PixelFormat::Nv21 => ("nv21", Some("4:2:0"), 8),
        PixelFormat::P010 => ("p010le", Some("4:2:0"), depth.max(10)),
        PixelFormat::P016 => ("p016le", Some("4:2:0"), depth.max(16)),
        PixelFormat::Yuv420p10 => ("yuv420p10le", Some("4:2:0"), depth.max(10)),
        PixelFormat::Yuv422p8 => ("yuv422p", Some("4:2:2"), 8),
        PixelFormat::Yuv444p8 => ("yuv444p", Some("4:4:4"), 8),
    }
}

fn gather(cx: &App) -> Option<Details> {
    let live = live_video(cx)?;
    let (path, meta, stream_times, _) = live.timeline_snapshot()?;
    let dummy = path
        .as_ref()
        .is_some_and(|path| is_dummy_video(&path.to_string_lossy()));
    let file = if dummy {
        tr(cx, "video-dummy-video").to_string()
    } else {
        path.map(|p| p.display().to_string()).unwrap_or_default()
    };
    let display_w = if meta.sar_num > 0 && meta.sar_den > 0 {
        i64::from(meta.width) * i64::from(meta.sar_num) / i64::from(meta.sar_den)
    } else {
        i64::from(meta.width)
    };
    let aspect = Ratio::reduced(display_w, i64::from(meta.height));
    let resolution = if aspect.num > 0 {
        format!(
            "{} × {} ({}:{})",
            meta.width, meta.height, aspect.num, aspect.den
        )
    } else {
        format!("{} × {}", meta.width, meta.height)
    };
    let fps = nominal_rate(meta.frame_count, meta.duration_ms);
    let decimal = rate_decimal(fps);
    let frame_rate = if is_variable_rate(&stream_times) {
        tr(cx, "video-variable").to_string()
    } else if rate_is_rounded(fps) {
        tr_args(
            cx,
            "video-fps-64e0dd4f",
            &[
                ("arg1", FluentValue::from(decimal)),
                ("arg2", FluentValue::from(fps.num)),
                ("arg3", FluentValue::from(fps.den)),
            ],
        )
    } else {
        tr_args(
            cx,
            "video-fps-3fca797e",
            &[("arg1", FluentValue::from(decimal))],
        )
    };
    let frames = meta.frame_count;
    let last_ms = live.frame_time_ms(frames - 1).unwrap_or_default();
    let length = tr_args(
        cx,
        "video-frames",
        &[
            ("count", FluentValue::from(frames)),
            (
                "arg1",
                FluentValue::from(length_text(i32::try_from(last_ms).unwrap_or(i32::MAX))),
            ),
        ],
    );
    let (colour_space, pixel_format) = if dummy {
        (
            tr_args(cx, "video-rgb-bit", &[("arg1", FluentValue::from(8))]),
            "bgra".to_owned(),
        )
    } else {
        match live.pixel_format() {
            None => (tr(cx, "video-unknown").to_string(), String::new()),
            Some(format) => {
                let (name, chroma, depth) = pixel_format_parts(format, meta.bit_depth);
                let text = match chroma {
                    None => tr_args(cx, "video-rgb-bit", &[("arg1", FluentValue::from(depth))]),
                    Some(chroma) => tr_args(
                        cx,
                        "video-yuv-bit-572a8a9f",
                        &[
                            ("arg1", FluentValue::from(chroma)),
                            ("arg2", FluentValue::from(depth)),
                        ],
                    ),
                };
                (text, name.to_owned())
            }
        }
    };
    let (tagged, matrix_name) =
        video_matrix(meta.color_space, meta.color_range, meta.width, meta.height);
    let matrix = if tagged {
        matrix_text(&matrix_name, cx)
    } else {
        tr_args(
            cx,
            "video-not-tagged-guessed-from-the",
            &[("arg1", FluentValue::from(matrix_text(&matrix_name, cx)))],
        )
    };
    let script = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|w| w.0.read(cx).active_session_entity())
        .and_then(|s| {
            s.read(cx)
                .session()
                .parts()
                .script_info(b"YCbCr Matrix")
                .map(|v| String::from_utf8_lossy(v).trim().to_owned())
        })
        .unwrap_or_default();
    let script_matrix = if script.is_empty() || script == matrix_name {
        String::new()
    } else {
        matrix_text(&script, cx)
    };
    Some(Details {
        file,
        resolution,
        frame_rate,
        frame_times_from: shown_media(cx)
            .filter(|media| media.frame_times.is_some())
            .map(|media| media.timecodes.clone()),
        length,
        colour_space,
        pixel_format,
        matrix,
        script_matrix,
    })
}

struct OpenVideoDetails(DialogWindowHandle);

pub(crate) struct VideoDetailsWindow {
    close_focus: FocusHandle,
    details: Details,
    values: Vec<Entity<InputState>>,
    handle: DialogHandle,
    _media: Option<Subscription>,
}

impl VideoDetailsWindow {
    fn new(details: Details, handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        let window = media_window(cx);
        let media = window_session(cx).map(|media| {
            cx.subscribe(&media, move |this, _, event: &MediaSessionChanged, cx| {
                if !event.timeline_changed {
                    return;
                }
                match for_window(window, cx, |cx| gather(cx)).flatten() {
                    Some(details) => {
                        this.details = details;
                        cx.notify();
                    }
                    None => {
                        if let Some(handle) = this.handle.borrow().clone() {
                            handle.reject(cx);
                        }
                    }
                }
            })
        });
        Self {
            close_focus: cx.focus_handle().tab_stop(true),
            details,
            values: Vec::new(),
            handle,
            _media: media,
        }
    }
}

impl Render for VideoDetailsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        let muted = rgba(ControlColours::active(cx).muted);
        let d = &self.details;
        let rate_name = if d.frame_times_from.is_some() {
            "video-video-stream-frame-rate"
        } else {
            "video-frame-rate"
        };
        let mut rows: Vec<(SharedString, String, Option<String>)> = vec![
            (tr(cx, "video-file"), d.file.clone(), None),
            (tr(cx, "video-resolution"), d.resolution.clone(), None),
            (tr(cx, rate_name), d.frame_rate.clone(), None),
        ];
        if let Some(file) = &d.frame_times_from {
            rows.push((tr(cx, "video-frame-times-from"), file.clone(), None));
        }
        rows.extend([
            (tr(cx, "video-length"), d.length.clone(), None),
            (
                tr(cx, "video-colour-space"),
                d.colour_space.clone(),
                (!d.pixel_format.is_empty()).then(|| d.pixel_format.clone()),
            ),
            (tr(cx, "video-colour-matrix"), d.matrix.clone(), None),
        ]);
        if !d.script_matrix.is_empty() {
            rows.push((
                tr(cx, "video-used-for-the-subtitles"),
                d.script_matrix.clone(),
                None,
            ));
        }
        let line = || div().h(px(24.0)).flex().items_center().whitespace_nowrap();
        let mut names = column(4.0, dir).flex_none().text_color(muted);
        let mut values = column(4.0, dir).flex_1().min_w_0();
        while self.values.len() < rows.len() {
            self.values.push(cx.new(|cx| InputState::new(window, cx)));
        }
        for (ix, (name, value, tip)) in rows.into_iter().enumerate() {
            let shown = &self.values[ix];
            if shown.read(cx).value() != value.as_str() {
                shown.update(cx, |shown, cx| shown.set_value(value, window, cx));
            }
            names = names.child(line().child(name.clone()));
            let value = line().id(("video-detail", ix)).w_full().child(
                Input::new(shown)
                    .readonly(true)
                    .appearance(false)
                    .h(px(20.0))
                    .px(px(0.0))
                    .py(px(0.0))
                    .text_size(UiFont::current(cx).size)
                    .aria_label(name),
            );
            values = values.child(with_tooltip(value, tip.map(SharedString::from)));
        }
        let table = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(16.0))
            .child(names)
            .child(values);
        dialog_body(460.0, table)
    }
}

impl DialogContent for VideoDetailsWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let accept = self.handle.clone();
        let close = push_button("video-details-close", tr(cx, "video-close"), true, true)
            .track_focus(&self.close_focus)
            .on_click(move |_, _, cx| {
                if let Some(handle) = accept.borrow().clone() {
                    handle.accept(cx);
                }
            });
        vec![close.into_any_element()]
    }
}

pub(crate) fn open_video_details(window: &mut Window, cx: &mut App) -> bool {
    let Some(details) = gather(cx) else {
        return false;
    };
    if let Some(open) = window_state::<OpenVideoDetails>(cx).map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| VideoDetailsWindow::new(details, handle.clone(), cx));
    let enter = handle.clone();
    let mut spec = DialogWindowSpec::titled("videoDetails", "video-video-details");
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.default_button = Some(view.read(cx).close_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(handle) = enter.borrow().clone() {
            handle.accept(cx);
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    set_window_state(OpenVideoDetails(opened), cx);
    true
}
