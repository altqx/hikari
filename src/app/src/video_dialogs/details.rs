use std::sync::Arc;

use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::VideoFrameSource as _;
use hikari_shell::{MediaSessionHandle, WorkspaceHandle};
use hikari_video::frame::PixelFormat;
use hikari_video::sources::{Ratio, length_text, rate_decimal, rate_is_rounded};

use super::kit::{Palette, Tip, dialog_frame, open_dialog_window, push_button, tr, tr_args};
use crate::video_wiring::LiveVideoHandle;

#[derive(Clone, Debug, Default, PartialEq)]
struct Details {
    file: String,
    resolution: String,
    frame_rate: String,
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
    let live = cx
        .try_global::<LiveVideoHandle>()
        .map(|h| Arc::clone(&h.0))?;
    let shown = live.metadata()?;
    let (path, meta, _, _) = live.timeline_snapshot()?;
    let dummy = path.is_none() && shown.path_label.starts_with("?dummy");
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
    let frame_rate = if rate_is_rounded(fps) {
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
    let last_ms = if frames > 0 && meta.duration_ms > 0 {
        meta.duration_ms - meta.duration_ms / frames
    } else {
        0
    };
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
        length,
        colour_space,
        pixel_format,
        matrix,
        script_matrix,
    })
}

pub(crate) struct VideoDetailsWindow {
    focus: FocusHandle,
    details: Details,
    _media: Option<Subscription>,
}

impl Focusable for VideoDetailsWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl VideoDetailsWindow {
    fn new(details: Details, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let media = cx
            .try_global::<MediaSessionHandle>()
            .map(|h| h.0.clone())
            .map(|media| {
                cx.observe_in(&media, window, |this, _, window, cx| match gather(cx) {
                    Some(details) => {
                        this.details = details;
                        cx.notify();
                    }
                    None => window.remove_window(),
                })
            });
        Self {
            focus: cx.focus_handle(),
            details,
            _media: media,
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if matches!(ev.keystroke.key.as_str(), "escape" | "enter") {
            window.remove_window();
        }
    }
}

impl Render for VideoDetailsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let d = &self.details;
        let mut rows: Vec<(SharedString, String, Option<String>)> = vec![
            (tr(cx, "video-file"), d.file.clone(), None),
            (tr(cx, "video-resolution"), d.resolution.clone(), None),
            (tr(cx, "video-frame-rate"), d.frame_rate.clone(), None),
            (tr(cx, "video-length"), d.length.clone(), None),
            (
                tr(cx, "video-colour-space"),
                d.colour_space.clone(),
                (!d.pixel_format.is_empty()).then(|| d.pixel_format.clone()),
            ),
            (tr(cx, "video-colour-matrix"), d.matrix.clone(), None),
        ];
        if !d.script_matrix.is_empty() {
            rows.push((
                tr(cx, "video-used-for-the-subtitles"),
                d.script_matrix.clone(),
                None,
            ));
        }
        let mut names = div().flex().flex_col().gap(px(4.0));
        let mut values = div().flex_1().min_w_0().flex().flex_col().gap(px(4.0));
        for (ix, (name, value, tip)) in rows.into_iter().enumerate() {
            names = names.child(
                div()
                    .h(px(24.0))
                    .pt(px(4.0))
                    .text_color(p.muted)
                    .whitespace_nowrap()
                    .child(name),
            );
            let mut cell = div()
                .id(("video-detail", ix))
                .h(px(24.0))
                .pt(px(4.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .child(SharedString::from(value));
            if let Some(tip) = tip {
                let tip = SharedString::from(tip);
                cell = cell.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone())).into());
            }
            values = values.child(cell);
        }
        let body = div()
            .w(px(460.0))
            .flex()
            .flex_row()
            .gap(px(16.0))
            .child(names)
            .child(values);
        let close = push_button("video-details-close", tr(cx, "video-close"), true, true, &p)
            .on_click(|_, window, _| window.remove_window());
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(dialog_frame(
                &p,
                body,
                Vec::new(),
                vec![close.into_any_element()],
            ))
    }
}

pub(crate) fn open_video_details(cx: &mut App) -> bool {
    let Some(details) = gather(cx) else {
        return false;
    };
    let title = tr(cx, "video-video-details");
    open_dialog_window(title, (508.0, 260.0), cx, move |window, cx| {
        VideoDetailsWindow::new(details, window, cx)
    })
}
