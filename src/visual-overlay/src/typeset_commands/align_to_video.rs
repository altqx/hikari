use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, RenderImage,
    Rgba, SharedString, Task, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_document::CommandRefusal;
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{ControlColours, busy_ring, spin_box_height};
use hikari_shell::{
    DialogContent, DialogWindowSpec, I18nHandle, LocaleDirectionExt as _, Modality, SettingsHandle,
    media_session_in, open_dialog_window,
};
use hikari_tools::timebase::LegacyTimebase;
use hikari_tools::{
    AlignSearch, BgraFrame, KeyColour, KeyPoint, KeyShape, MAX_ALIGN_TOLERANCE, align_active_line,
    key_point_holds, key_shape, pixel_colour,
};
use hikari_video::frame::{VideoDecoder, VideoDecoderFactory};

use crate::dialog_kit::{DialogHandle, Number, NumberBoxes, push_button};
use crate::host::editable_session_entity;
use crate::video_analysis::{AnalysisDecoders, colour_name, hex};
use crate::views::translate;
use crate::widgets::{
    BoundsCell, Palette, bounds_probe, column, fit, fitted_picture, row, tip_builder,
};
use crate::window_tools::{ToolDialog, dialog_opened, open_dialog, shell_of};

const SPIN_WIDTH: f32 = 120.0;

type SharedDecoder = Arc<Mutex<Box<dyn VideoDecoder>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Problem {
    NoVideo,
    NoLine,
    DecodeFailed,
    ReadOnly,
}

impl Problem {
    fn ftl(self) -> &'static str {
        match self {
            Self::NoVideo => "video-open-a-video-first",
            Self::NoLine => "video-select-a-line-to-align",
            Self::DecodeFailed => "video-a-frame-of-the-video",
            Self::ReadOnly => "video-the-subtitles-are-read-only",
        }
    }
}

struct Still {
    image: Arc<RenderImage>,
    bgra: Vec<u8>,
    width: i32,
    height: i32,
    index: i32,
}

impl Still {
    fn frame(&self) -> BgraFrame<'_> {
        BgraFrame {
            width: self.width,
            height: self.height,
            stride: self.width as usize * 4,
            bgra: &self.bgra,
            ycbcr: false,
        }
    }
}

fn packed(bgra: Vec<u8>, width: u32, height: u32, stride: usize) -> Vec<u8> {
    let row = width as usize * 4;
    if stride == row {
        return bgra;
    }
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        if let Some(line) = bgra.get(y * stride..y * stride + row) {
            out.extend_from_slice(line);
        }
    }
    out
}

fn has_video(shell: WindowId, cx: &App) -> bool {
    media_session_in(shell, cx).is_some_and(|media| media.read(cx).timeline().video().is_some())
}

fn video_timebase(shell: WindowId, cx: &App) -> Option<LegacyTimebase> {
    let media = media_session_in(shell, cx)?;
    let timeline = media.read(cx).timeline();
    timeline.video()?;
    let timecodes = timeline.timecodes();
    let count = timecodes.frame_count();
    let (start, end) = timecodes.frame_bounds_ms(0)?;
    if count <= 0 || end <= start {
        return None;
    }
    let starts = (0..count)
        .map(|f| timecodes.ms_at_frame(f).unwrap_or(0) as i32)
        .collect();
    Some(LegacyTimebase::new(starts, 1000.0 / (end - start) as f64))
}

fn tolerance(cx: &App) -> i32 {
    cx.try_global::<SettingsHandle>().map_or(0, |h| {
        h.0.read(cx)
            .integer(ids::VIDEO_ALIGN_TOLERANCE, WindowId(0))
            .clamp(0, i64::from(MAX_ALIGN_TOLERANCE)) as i32
    })
}

fn set_tolerance(value: i32, cx: &mut App) {
    let value = value.clamp(0, MAX_ALIGN_TOLERANCE);
    if value == tolerance(cx) {
        return;
    }
    if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        let _ = handle.update(cx, |s, scx| {
            s.set(
                ids::VIDEO_ALIGN_TOLERANCE,
                SettingValue::Int(i64::from(value)),
                scx,
            )
        });
    }
}

fn searching_text(checked: i32, cx: &App) -> String {
    let mut fa = FluentArgs::new();
    fa.set("count", i64::from(checked));
    cx.try_global::<I18nHandle>().map_or_else(
        || "video-searching-frames-checked".to_owned(),
        |h| h.0.read(cx).format("video-searching-frames-checked", &fa),
    )
}

pub struct AlignToVideoWindow {
    numbers: NumberBoxes<Self>,
    shell: WindowId,
    focus: FocusHandle,
    align_focus: FocusHandle,
    handle: DialogHandle,
    path: PathBuf,
    factory: Arc<dyn VideoDecoderFactory>,
    frame_count: i32,
    decoder: Option<SharedDecoder>,
    still: Option<Still>,
    still_cell: BoundsCell,
    point: KeyPoint,
    shape: Option<KeyShape>,
    search: Option<AlignSearch>,
    generation: u64,
    problem: Option<Problem>,
    _task: Option<Task<()>>,
}

impl Focusable for AlignToVideoWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AlignToVideoWindow {
    fn load_still(&mut self, frame: i64, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        let path = self.path.clone();
        let factory = self.factory.clone();
        self._task = Some(cx.spawn(async move |this, cx| {
            let exec = cx.background_executor().clone();
            let loaded = exec
                .spawn(async move {
                    let mut decoder = factory.open(&path).ok()?;
                    let mut buf = Vec::new();
                    let (w, h, stride) = decoder.decode_bgra(frame, &mut buf).ok()?;
                    Some((decoder, packed(buf, w, h, stride), w, h))
                })
                .await;
            let _ = this.update(cx, |w, cx| {
                if w.generation != generation {
                    return;
                }
                match loaded {
                    Some((decoder, bgra, width, height)) => {
                        w.set_still(decoder, bgra, width, height, frame as i32, cx)
                    }
                    None => w.stop(Problem::DecodeFailed, cx),
                }
            });
        }));
    }

    fn set_still(
        &mut self,
        decoder: Box<dyn VideoDecoder>,
        bgra: Vec<u8>,
        width: u32,
        height: u32,
        index: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(buffer) = image::RgbaImage::from_raw(width, height, bgra.clone()) else {
            self.stop(Problem::DecodeFailed, cx);
            return;
        };
        self.decoder = Some(Arc::new(Mutex::new(decoder)));
        self.still = Some(Still {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
            bgra,
            width: width as i32,
            height: height as i32,
            index,
        });
        let (x, y) = (self.point.x, self.point.y);
        self.pick(x, y, cx);
    }

    fn ready(&self) -> bool {
        self.still.is_some()
    }

    fn searching(&self) -> bool {
        self.search.is_some()
    }

    fn pick(&mut self, x: i32, y: i32, cx: &mut Context<Self>) {
        let Some(still) = self.still.as_ref() else {
            return;
        };
        self.point.x = x.clamp(0, still.width - 1);
        self.point.y = y.clamp(0, still.height - 1);
        self.point.colour =
            pixel_colour(&still.frame(), self.point.x, self.point.y).unwrap_or_default();
        cx.notify();
    }

    fn stop(&mut self, problem: Problem, cx: &mut Context<Self>) {
        self.generation += 1;
        self.search = None;
        self.problem = Some(problem);
        cx.notify();
    }

    fn accept(&self, cx: &mut App) {
        if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn cancel_search(&mut self) {
        self.generation += 1;
        self.search = None;
        self._task = None;
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        self.cancel_search();
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn align(&mut self, cx: &mut Context<Self>) {
        if !self.ready() || self.searching() {
            return;
        }
        for (changed, value) in self.numbers.typed(cx) {
            changed(self, value, cx);
        }
        if !has_video(self.shell, cx) {
            self.stop(Problem::NoVideo, cx);
            return;
        }
        if editable_session_entity(self.shell, cx)
            .is_none_or(|e| e.read(cx).session().selection().active.is_none())
        {
            self.stop(Problem::NoLine, cx);
            return;
        }
        self.point.tolerance = tolerance(cx);
        let Some(still) = self.still.as_ref() else {
            return;
        };
        let Some(shape) = key_shape(&still.frame(), self.point) else {
            return;
        };
        self.shape = Some(shape);
        self.problem = None;
        self.generation += 1;
        self.search = Some(AlignSearch::new(still.index, self.frame_count));
        cx.notify();
        self.search_frames(cx);
    }

    fn search_frames(&mut self, cx: &mut Context<Self>) {
        let (Some(decoder), Some(shape)) = (self.decoder.clone(), self.shape) else {
            self.stop(Problem::DecodeFailed, cx);
            return;
        };
        let generation = self.generation;
        let point = self.point;
        self._task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |w, _| {
                    (w.generation == generation)
                        .then(|| w.search.as_ref().map(AlignSearch::next))
                        .flatten()
                });
                let next = match next {
                    Ok(Some(Some(next))) => next,
                    Ok(Some(None)) => {
                        let _ = this.update(cx, |w, cx| {
                            if w.generation == generation {
                                w.found(cx);
                            }
                        });
                        return;
                    }
                    _ => return,
                };
                let decoder = decoder.clone();
                let holds = cx
                    .background_executor()
                    .spawn(async move {
                        let mut buf = Vec::new();
                        let mut decoder = decoder.lock().unwrap_or_else(|e| e.into_inner());
                        let (w, h, stride) = decoder.decode_bgra(i64::from(next), &mut buf).ok()?;
                        let frame = BgraFrame {
                            width: w as i32,
                            height: h as i32,
                            stride,
                            bgra: &buf,
                            ycbcr: false,
                        };
                        Some(key_point_holds(&frame, point, shape))
                    })
                    .await;
                let go_on = this
                    .update(cx, |w, cx| {
                        if w.generation != generation || w.search.is_none() {
                            return false;
                        }
                        let Some(holds) = holds else {
                            w.stop(Problem::DecodeFailed, cx);
                            return false;
                        };
                        if let Some(search) = w.search.as_mut() {
                            search.report(holds);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go_on {
                    return;
                }
            }
        }));
    }

    fn found(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.search.take() else {
            return;
        };
        let (Some(timebase), Some(entity)) = (
            video_timebase(self.shell, cx),
            editable_session_entity(self.shell, cx),
        ) else {
            let problem = if has_video(self.shell, cx) {
                Problem::NoLine
            } else {
                Problem::NoVideo
            };
            self.stop(problem, cx);
            return;
        };
        let done = entity.update(cx, |doc, dcx| {
            doc.update_session(dcx, |session| {
                align_active_line(session, &timebase, search.first(), search.last())
            })
        });
        match done {
            Ok(()) => self.accept(cx),
            Err(CommandRefusal::ReadOnly | CommandRefusal::Protected) => {
                self.stop(Problem::ReadOnly, cx)
            }
            Err(_) => self.stop(Problem::NoLine, cx),
        }
    }

    fn frame_point(&self, position: Point<Pixels>) -> Option<(i32, i32)> {
        let still = self.still.as_ref()?;
        let (zoom, left, top) = fit(self.still_cell.get(), still.width, still.height);
        Some((
            ((f32::from(position.x) - left) / zoom).floor() as i32,
            ((f32::from(position.y) - top) / zoom).floor() as i32,
        ))
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let step = if ks.modifiers.shift { 10 } else { 1 };
        let (x, y) = (self.point.x, self.point.y);
        let picking = self.ready() && !self.searching();
        match ks.key.as_str() {
            "left" if picking => self.pick(x - step, y, cx),
            "right" if picking => self.pick(x + step, y, cx),
            "up" if picking => self.pick(x, y - step, cx),
            "down" if picking => self.pick(x, y + step, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for AlignToVideoWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let ready = self.ready();
        let picking = ready && !self.searching();

        let mut still_box = div()
            .id("align-to-video-still")
            .relative()
            .flex_basis(px(640.0))
            .flex_grow_1()
            .flex_shrink_1()
            .min_w(px(240.0))
            .min_h(px(135.0))
            .h_full()
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .cursor(gpui::CursorStyle::Crosshair)
            .role(gpui::accesskit::Role::Image)
            .aria_label(translate(cx, "video-video-frame"))
            .aria_description(translate(cx, "video-arrow-keys-move-the-point-bc9cd0a2"))
            .child(bounds_probe(self.still_cell.clone(), Some(cx.entity_id())));
        if let Some(still) = self.still.as_ref() {
            let b = self.still_cell.get();
            let (zoom, left, top) = fit(b, still.width, still.height);
            let mx = left - f32::from(b.origin.x) + (self.point.x as f32 + 0.5) * zoom;
            let my = top - f32::from(b.origin.y) + (self.point.y as f32 + 0.5) * zoom;
            let ring = |size: f32, thick: bool, colour: Rgba| {
                let ring = div()
                    .absolute()
                    .left(px(mx - size / 2.0))
                    .top(px(my - size / 2.0))
                    .w(px(size))
                    .h(px(size))
                    .rounded(px(size / 2.0));
                (if thick {
                    ring.border_2()
                } else {
                    ring.border_1()
                })
                .border_color(colour)
            };
            still_box = still_box
                .child(fitted_picture(&still.image, b, still.width, still.height))
                .child(ring(13.0, true, gpui::black().into()))
                .child(ring(11.0, false, gpui::white().into()));
            if picking {
                still_box = still_box
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            if ev.click_count >= 2 {
                                this.align(cx);
                                return;
                            }
                            if let Some((x, y)) = this.frame_point(ev.position) {
                                this.pick(x, y, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if ev.pressed_button == Some(MouseButton::Left)
                            && !this.searching()
                            && let Some((x, y)) = this.frame_point(ev.position)
                        {
                            this.pick(x, y, cx);
                        }
                    }));
            }
        } else if self.problem.is_none() {
            still_box = still_box.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(busy_ring(
                        "align-to-video-reading",
                        32.0,
                        &ControlColours::active(cx),
                    )),
            );
        }

        let dir = p.dir;
        let label = |text: SharedString, height: f32| {
            div()
                .h(px(height))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .child(text)
        };
        let colour = self.point.colour;
        let rgb = [colour.r, colour.g, colour.b];
        let swatch = Rgba {
            r: f32::from(colour.r) / 255.0,
            g: f32::from(colour.g) / 255.0,
            b: f32::from(colour.b) / 255.0,
            a: 1.0,
        };
        let spin_height = spin_box_height(window, cx);
        let labels = column(8.0, dir)
            .flex_none()
            .child(label("X".into(), spin_height))
            .child(label("Y".into(), spin_height))
            .child(label(translate(cx, "video-colour-afb30090"), 22.0))
            .child(label(translate(cx, "video-tolerance"), spin_height));
        let x = self.numbers.show(
            Number {
                id: "align-to-video-x",
                name_id: "video-point-x",
                value: self.point.x,
                enabled: picking,
            },
            |this, x, cx| this.pick(x, this.point.y, cx),
            window,
            cx,
        );
        let y = self.numbers.show(
            Number {
                id: "align-to-video-y",
                name_id: "video-point-y",
                value: self.point.y,
                enabled: picking,
            },
            |this, y, cx| this.pick(this.point.x, y, cx),
            window,
            cx,
        );
        let tolerance = self.numbers.show(
            Number {
                id: "align-to-video-tolerance-spin",
                name_id: "video-tolerance",
                value: tolerance(cx),
                enabled: picking,
            },
            |_, value, cx| {
                set_tolerance(value, cx);
                cx.notify();
            },
            window,
            cx,
        );
        let fields = column(8.0, dir)
            .flex_none()
            .child(x.w(px(SPIN_WIDTH)))
            .child(y.w(px(SPIN_WIDTH)))
            .child(
                div()
                    .id("align-to-video-colour")
                    .w(px(56.0))
                    .h(px(22.0))
                    .rounded(px(3.0))
                    .bg(swatch)
                    .border_1()
                    .border_color(p.line)
                    .a11y_static_text(colour_name(rgb, cx))
                    .tooltip(tip_builder(hex(rgb))),
            )
            .child(
                div()
                    .id("align-to-video-tolerance")
                    .tooltip(tip_builder(translate(cx, "video-how-far-a-colour-may")))
                    .child(tolerance.w(px(SPIN_WIDTH))),
            );
        let controls = row(8.0, dir)
            .items_start()
            .flex_none()
            .when(!picking, |d| d.opacity(0.45))
            .child(labels)
            .child(fields);

        let mut body = div()
            .id("align-to-video")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .w_full()
            .flex_grow_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_align_for(dir)
            .child(
                div()
                    .text_color(p.muted)
                    .w_0()
                    .min_w_full()
                    .child(translate(cx, "video-click-a-point-that-keeps")),
            )
            .child(
                div()
                    .flex_basis(px(362.0))
                    .flex_grow_1()
                    .min_h(px(135.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_start()
                    .gap(px(12.0))
                    .child(still_box)
                    .child(controls),
            );
        if let Some(search) = self.search.as_ref() {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(busy_ring(
                        "align-to-video-searching",
                        20.0,
                        &ControlColours::active(cx),
                    ))
                    .child(searching_text(search.checked(), cx)),
            );
        }
        if let Some(problem) = self.problem {
            body = body.child(
                div()
                    .text_color(p.danger)
                    .child(translate(cx, problem.ftl())),
            );
        }
        body
    }
}

impl DialogContent for AlignToVideoWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let picking = self.ready() && !self.searching();
        let align = push_button(
            "align-to-video-align",
            translate(cx, "video-align"),
            true,
            picking,
        )
        .track_focus(&self.align_focus);
        let align = if picking {
            align.on_click(cx.listener(|this, _, _, cx| this.align(cx)))
        } else {
            align
        };
        let cancel = push_button(
            "align-to-video-cancel",
            translate(cx, "video-cancel"),
            false,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![align.into_any_element(), cancel.into_any_element()]
    }
}

fn open_with(current: Option<i64>, window: &mut Window, cx: &mut App) -> Result<bool, Problem> {
    let Some(shell) = shell_of(window, cx) else {
        return Ok(false);
    };
    if let Some(open) = open_dialog(shell, ToolDialog::AlignToVideo, cx) {
        open.raise(cx);
        return Ok(true);
    }
    let current = current.ok_or(Problem::NoVideo)?;
    let media = media_session_in(shell, cx).ok_or(Problem::NoVideo)?;
    let (path, frame_count) = {
        let tl = media.read(cx).timeline();
        let (Some(_), Some(path)) = (tl.video(), tl.video_path()) else {
            return Err(Problem::NoVideo);
        };
        (path.to_path_buf(), tl.timecodes().frame_count())
    };
    let factory = cx
        .try_global::<AnalysisDecoders>()
        .map(|d| d.0.clone())
        .ok_or(Problem::NoVideo)?;
    if editable_session_entity(shell, cx)
        .is_none_or(|e| e.read(cx).session().selection().active.is_none())
    {
        return Err(Problem::NoLine);
    }
    media.update(cx, |m, mcx| {
        m.pause(Instant::now(), mcx);
    });
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| AlignToVideoWindow {
        numbers: NumberBoxes::default(),
        shell,
        focus: cx.focus_handle(),
        align_focus: cx.focus_handle().tab_stop(true),
        handle: handle.clone(),
        path,
        factory,
        frame_count: i32::try_from(frame_count).unwrap_or(i32::MAX),
        decoder: None,
        still: None,
        still_cell: Rc::new(Cell::new(Bounds::default())),
        point: KeyPoint {
            x: 0,
            y: 0,
            colour: KeyColour::default(),
            tolerance: 0,
        },
        shape: None,
        search: None,
        generation: 0,
        problem: None,
        _task: None,
    });
    let enter = view.downgrade();
    let reject = view.downgrade();
    let mut spec = DialogWindowSpec::new("alignToVideo", translate(cx, "video-align-to-video"));
    spec.modality = Modality::Window;
    spec.resizable = true;
    spec.smallest_width = Some(px(887.0));
    spec.smallest_height = Some(px(486.0));
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).align_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.align(cx));
        }
    }));
    spec.on_reject = Some(Rc::new(move |_, cx| {
        if let Some(view) = reject.upgrade() {
            view.update(cx, |this, _| this.cancel_search());
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view.clone(), spec) else {
        return Ok(false);
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::AlignToVideo, opened, cx);
    view.update(cx, |this, cx| this.load_still(current, cx));
    Ok(true)
}

/// Opens "Align to video" on the shown frame `current` for the active line, or returns why it can't.
pub fn open_align_to_video(
    current: Option<i64>,
    window: &mut Window,
    cx: &mut App,
) -> Result<bool, String> {
    open_with(current, window, cx).map_err(|p| translate(cx, p.ftl()).to_string())
}
