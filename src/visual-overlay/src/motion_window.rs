use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, EntityId, FocusHandle,
    Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    SharedString, Stateful, Subscription, Window, div, prelude::*, px,
};
use hikari_document::DocumentSession;
use hikari_i18n::FluentArgs;
use hikari_motion_data::{
    ExtendAt, ExtendFailure, ExtendProblem, ExtendTrackingOptions, FitConfidence, FrameTimes,
    MotionProblem, MotionSettings, PolynomialFit, SeriesFits, Track as MotionTrack, apply_motion,
    check_extend, check_motion, derive_motion, extend_track, extend_tracked_lines,
    extrapolate_moves, revert_motion, worst_confidence,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogContent, DialogWindowSpec, I18nHandle, Modality,
    SettingsHandle, WorkspaceHandle, colour_to_rgba, media_session_in, open_dialog_window,
};
use serde_json::json;

use crate::commands::shell_for;
use crate::dialog_kit::{
    DialogHandle, Number, NumberBoxes, check_box, combo_box, icon_push_button, push_button,
};
use crate::grid_lines::ShownLines;
use crate::host::{commit_typed_text, editable_session_entity};
use crate::tracking_file::choose_tracking_file;
use crate::typeset_commands::when_editing;
use crate::views::translate;
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, below, bounds_probe, icon, popup_menu, tip_builder,
};
use crate::window_tools::{ToolDialog, active_shell, dialog_opened, open_dialog, shell_of};

pub(crate) fn tr(
    cx: &App,
    id: &'static str,
    count: Option<i64>,
    args: &[(&'static str, String)],
) -> String {
    let mut fa = FluentArgs::new();
    if let Some(count) = count {
        fa.set("count", count);
    }
    for (k, v) in args {
        fa.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &fa))
        .unwrap_or_else(|| id.to_owned())
}

fn trim_zeros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s.to_owned()
    }
}

pub(crate) fn general(value: f64, precision: i32) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    if value == 0.0 {
        return "0".to_owned();
    }
    let exp = value.abs().log10().floor() as i32;
    if exp < -4 || exp >= precision {
        let s = format!("{:.*e}", (precision - 1).max(0) as usize, value);
        let (mantissa, e) = s.split_once('e').unwrap_or((&s, "0"));
        let e: i32 = e.parse().unwrap_or(0);
        let sign = if e < 0 { '-' } else { '+' };
        return format!("{}e{sign}{:02}", trim_zeros(mantissa), e.abs());
    }
    let decimals = (precision - 1 - exp).max(0) as usize;
    trim_zeros(&format!("{value:.decimals$}"))
}

fn frame_starts(shell: WindowId, cx: &App) -> Option<Vec<i64>> {
    let media = media_session_in(shell, cx)?;
    let media = media.read(cx);
    media.timeline().video()?;
    let tc = media.timeline().timecodes();
    let count = tc.frame_count().min(4_000_000);
    if count < 2 {
        return None;
    }
    (0..count).map(|f| tc.ms_at_frame(f)).collect()
}

fn motion_times(shell: WindowId, cx: &App) -> Option<FrameTimes> {
    FrameTimes::from_frame_starts(frame_starts(shell, cx)?)
}

pub(crate) fn lines_label(shell: WindowId, session: &DocumentSession, cx: &App) -> String {
    let filter = ShownLines::now(shell, cx);
    let (mut first, mut last) = (0, 0);
    for (row, line) in session.document().lines().enumerate() {
        if !session.selection().selected.contains(&line.id) || !filter.contains(line.id) {
            continue;
        }
        if first == 0 {
            first = row + 1;
        }
        last = row + 1;
    }
    if first == last {
        tr(cx, "tracking-line", None, &[("arg1", first.to_string())])
    } else {
        tr(
            cx,
            "tracking-lines",
            None,
            &[("arg1", first.to_string()), ("arg2", last.to_string())],
        )
    }
}

fn series_name(index: usize, cx: &App) -> SharedString {
    translate(
        cx,
        match index {
            0 | 1 => "tracking-position",
            2 | 3 => "tracking-scale",
            _ => "tracking-rotation",
        },
    )
}

fn worst_fit(fits: &SeriesFits) -> (usize, &PolynomialFit) {
    let mut out = (0, &fits[0]);
    for (i, fit) in fits.iter().enumerate().skip(1) {
        if fit.confidence() > out.1.confidence() {
            out = (i, fit);
        }
    }
    out
}

fn position_fit(fits: &SeriesFits) -> &PolynomialFit {
    if fits[0].rmse >= fits[1].rmse {
        &fits[0]
    } else {
        &fits[1]
    }
}

fn extend_problem_text(failure: ExtendFailure, frames: i32, cx: &App) -> String {
    let row = || vec![("arg1", failure.row.to_string())];
    match failure.problem {
        ExtendProblem::TooFewLines => {
            translate(cx, "tracking-select-two-or-more-lines-4fb3b220").to_string()
        }
        ExtendProblem::NotFrameByFrame => tr(cx, "tracking-line-isn-t-the-next", None, &row()),
        ExtendProblem::Animated => tr(cx, "tracking-line-is-animated-t-move", None, &row()),
        ExtendProblem::NoPosition => tr(cx, "tracking-line-has-no-pos", None, &row()),
        ExtendProblem::BeforeVideo => tr(
            cx,
            "tracking-the-video-has-fewer-than",
            Some(i64::from(frames)),
            &row(),
        ),
        ExtendProblem::Refused => translate(cx, "tracking-the-lines-can-t-be").to_string(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Idle,
    Ok,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub(crate) struct Status {
    pub kind: Kind,
    pub text: String,
    pub can_apply: bool,
}

impl Status {
    pub fn new(kind: Kind, text: impl ToString, can_apply: bool) -> Self {
        Self {
            kind,
            text: text.to_string(),
            can_apply,
        }
    }

    pub fn idle() -> Self {
        Self::new(Kind::Idle, String::new(), false)
    }
}

pub(crate) fn status_row(kind: Kind, text: String, window: &Window, cx: &App) -> Div {
    let p = Palette::of(cx);
    let (tint, tint_colour) = match kind {
        Kind::Error => (p.danger, p.roles.danger()),
        Kind::Warning => (colour_to_rgba(p.roles.warning()), p.roles.warning()),
        Kind::Idle => (p.muted, p.roles.muted()),
        Kind::Ok => (p.text, p.roles.text()),
    };
    let role = match kind {
        Kind::Ok => "run-applied",
        Kind::Warning => "notice-warning",
        Kind::Error => "notice-error",
        Kind::Idle => "notice-info",
    };
    div()
        .w_full()
        .min_h(px(34.0))
        .flex()
        .flex_row()
        .gap(px(6.0))
        .children(icon(role, 14.0, tint_colour, window, cx).map(|i| div().mt(px(1.0)).child(i)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .text_color(tint)
                .child(SharedString::from(text)),
        )
}

fn check(
    id: impl Into<gpui::ElementId>,
    text: SharedString,
    checked: bool,
    enabled: bool,
    p: &Palette,
) -> Stateful<Div> {
    let b = check_box(id, text, checked, p);
    if enabled { b } else { b.opacity(0.45) }
}

fn toggle<T: 'static>(
    id: &'static str,
    text: SharedString,
    checked: bool,
    enabled: bool,
    p: &Palette,
    cx: &mut Context<T>,
    flip: fn(&mut T),
) -> Stateful<Div> {
    check(id, text, checked, enabled, p).when(enabled, |b| {
        b.on_click(cx.listener(move |this, _, _, cx| {
            flip(this);
            cx.notify();
        }))
    })
}

fn rule(p: &Palette) -> Div {
    div().h(px(1.0)).w_full().bg(p.line)
}

fn heading(text: SharedString, p: &Palette) -> Div {
    div()
        .mt(px(2.0))
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.muted)
        .child(text)
}

fn row(gap: f32) -> Div {
    div().flex().flex_row().items_center().gap(px(gap))
}

pub(crate) fn clipboard_text(cx: &App) -> String {
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

fn settings_text(id: &str, cx: &App) -> String {
    cx.try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).text(id, WindowId(0)))
        .unwrap_or_default()
}

fn save_setting(id: &'static str, value: String, cx: &mut App) {
    if let Some(h) = cx.try_global::<SettingsHandle>().cloned() {
        h.0.update(cx, |s, scx| {
            let _ = s.set(id, value, scx);
        });
    }
}

trait DataFields: Sized + 'static {
    fn field(&mut self, index: usize) -> &mut DataField;
    fn touched(&mut self);
    fn focus_field(&mut self, index: usize);
}

#[derive(Default)]
struct DataField {
    text: String,
    load_error: String,
}

fn set_field<T: DataFields>(this: &mut T, index: usize, text: String, cx: &mut Context<T>) {
    let field = this.field(index);
    field.text = text;
    field.load_error.clear();
    this.touched();
    cx.notify();
}

fn open_tracking_file<T: DataFields>(index: usize, cx: &mut Context<T>) {
    choose_tracking_file(cx, move |this, read, cx| match read {
        Ok(text) => set_field(this, index, text, cx),
        Err(message) => {
            this.field(index).load_error = message;
            cx.notify();
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn data_field<T: DataFields>(
    id: &'static str,
    index: usize,
    title: SharedString,
    field: &DataField,
    box_height: f32,
    focused: bool,
    status: (Kind, String),
    window: &Window,
    cx: &mut Context<T>,
) -> Div {
    let p = Palette::of(cx);
    let (kind, text) = if field.load_error.is_empty() {
        status
    } else {
        (Kind::Error, field.load_error.clone())
    };
    div()
        .w(px(400.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            row(2.0)
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    icon_push_button((id, 0usize), "edit-paste", &p, window, cx)
                        .tooltip(tip_builder(translate(cx, "tracking-paste")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            set_field(this, index, clipboard_text(cx), cx);
                        })),
                )
                .child(
                    icon_push_button((id, 1usize), "folder-open", &p, window, cx)
                        .tooltip(tip_builder(translate(cx, "tracking-open-file")))
                        .on_click(cx.listener(move |_, _, _, cx| open_tracking_file(index, cx))),
                ),
        )
        .child(
            div()
                .id((id, 2usize))
                .h(px(box_height))
                .p(px(6.0))
                .overflow_y_scroll()
                .bg(p.field)
                .border_1()
                .border_color(if focused { p.accent } else { p.line })
                .font_family("monospace")
                .text_size(px(12.0))
                .child(SharedString::from(field.text.clone()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.focus_field(index);
                        cx.notify();
                    }),
                ),
        )
        .child(status_row(kind, text, window, cx))
}

struct Opening {
    shell: WindowId,
    session: EntityId,
    times: FrameTimes,
    frames: i32,
    first_frame: i64,
    lines: String,
    current_frame: Option<i64>,
}

fn opening(shell: WindowId, cx: &App) -> Option<Opening> {
    let entity = editable_session_entity(shell, cx)?;
    let times = motion_times(shell, cx)?;
    let session = entity.read(cx).session();
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    let check = check_motion(session, &times, 0, Some(&shown));
    if check.problem == Some(MotionProblem::NoLines) || check.frames <= 0 {
        return None;
    }
    let current_frame =
        media_session_in(shell, cx).and_then(|media| media.read(cx).current_frame());
    Some(Opening {
        shell,
        session: entity.entity_id(),
        frames: check.frames,
        first_frame: check.first_frame,
        lines: lines_label(shell, session, cx),
        times,
        current_frame,
    })
}

fn frames_label(o: &Opening, cx: &App) -> String {
    tr(
        cx,
        "tracking-frames-3b0f5b9f",
        None,
        &[
            ("arg1", o.lines.clone()),
            ("arg2", o.first_frame.to_string()),
            (
                "arg3",
                (o.first_frame + i64::from(o.frames) - 1).to_string(),
            ),
        ],
    )
}

struct MotionStatus {
    main: Status,
    clip_kind: Kind,
    clip_text: String,
    data_frames: Option<i32>,
}

/// qt-final `MotionDataWindow`: applies After Effects keyframe data to the selected lines.
pub struct MotionDataWindow {
    numbers: NumberBoxes<Self>,
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    at: Opening,
    main: DataField,
    clip: DataField,
    focused: usize,
    relative_frame: i32,
    position: bool,
    o: MotionSettings,
    data_start: i32,
    failure: String,
    _workspace: Option<Subscription>,
}

impl Focusable for MotionDataWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DataFields for MotionDataWindow {
    fn field(&mut self, index: usize) -> &mut DataField {
        if index == 0 {
            &mut self.main
        } else {
            &mut self.clip
        }
    }

    fn touched(&mut self) {
        self.failure.clear();
    }

    fn focus_field(&mut self, index: usize) {
        self.focused = index;
    }
}

impl MotionDataWindow {
    fn settings(&self) -> MotionSettings {
        MotionSettings {
            x: self.position && self.o.x,
            y: self.position && self.o.y,
            absolute: self.position && self.o.absolute,
            ..self.o
        }
    }

    fn data_start(&self) -> i32 {
        if self.o.extrapolate {
            self.data_start
        } else {
            0
        }
    }

    fn status(&self, cx: &App) -> MotionStatus {
        let finish = |main: Status,
                      clip_kind: Kind,
                      clip_text: String,
                      data_frames: Option<i32>| MotionStatus {
            main,
            clip_kind,
            clip_text,
            data_frames,
        };
        if self.main.text.trim().is_empty() {
            return finish(
                Status::new(
                    Kind::Idle,
                    translate(cx, "tracking-paste-the-after-effects-keyframe"),
                    false,
                ),
                Kind::Idle,
                String::new(),
                None,
            );
        }
        let Some(entity) = editable_session_entity(self.at.shell, cx) else {
            return finish(Status::idle(), Kind::Idle, String::new(), None);
        };
        let Some(track) = hikari_motion_data::parse(self.main.text.as_bytes()) else {
            return finish(
                Status::new(
                    Kind::Error,
                    translate(cx, "tracking-this-isn-t-motion-data-6850763b"),
                    false,
                ),
                Kind::Idle,
                String::new(),
                None,
            );
        };
        let count = track.frames();
        let filter = ShownLines::now(self.at.shell, cx);
        let shown = |id| filter.contains(id);
        let check = check_motion(
            entity.read(cx).session(),
            &self.at.times,
            count,
            Some(&shown),
        );
        if check.problem == Some(MotionProblem::NoLines) {
            return finish(
                Status::new(
                    Kind::Error,
                    translate(cx, "tracking-select-the-lines-to-track"),
                    false,
                ),
                Kind::Idle,
                String::new(),
                Some(count),
            );
        }
        let (first, last) = (
            check.first_frame,
            check.first_frame + i64::from(check.frames) - 1,
        );
        let data_start = self.data_start();
        let mut main = if data_start > 0 && count < check.frames {
            let before = data_start - 1;
            let after = check.frames - count - before;
            if after < 0 {
                return finish(
                    Status::new(
                        Kind::Error,
                        tr(
                            cx,
                            "tracking-the-data-starts-at-frame",
                            None,
                            &[("arg1", data_start.to_string())],
                        ),
                        false,
                    ),
                    Kind::Idle,
                    String::new(),
                    Some(count),
                );
            }
            let extended = extend_track(&track, before, after);
            let mut text = tr(
                cx,
                "tracking-frame-s-of-data-for",
                Some(i64::from(count)),
                &[
                    ("arg1", check.frames.to_string()),
                    ("arg2", before.to_string()),
                    ("arg3", after.to_string()),
                ],
            );
            let mut kind = Kind::Ok;
            for (fits, at_start) in [(&extended.before, true), (&extended.after, false)] {
                let Some(fits) = fits else {
                    continue;
                };
                if worst_confidence(fits) == FitConfidence::Good {
                    continue;
                }
                let (series, _) = worst_fit(fits);
                let (from, to) = if at_start {
                    (first, first + i64::from(before) - 1)
                } else {
                    (last - i64::from(after) + 1, last)
                };
                text.push(' ');
                text.push_str(&tr(
                    cx,
                    if at_start {
                        "tracking-fits-poorly-at-the-start"
                    } else {
                        "tracking-fits-poorly-at-the-end"
                    },
                    None,
                    &[
                        ("arg1", series_name(series, cx).to_string()),
                        ("arg2", from.to_string()),
                        ("arg3", to.to_string()),
                    ],
                ));
                kind = Kind::Warning;
                break;
            }
            Status::new(kind, text, true)
        } else if check.problem == Some(MotionProblem::Length) {
            return finish(
                Status::new(
                    Kind::Error,
                    tr(
                        cx,
                        "tracking-the-data-has-frame-s-4298a4da",
                        Some(i64::from(count)),
                        &[
                            ("arg1", check.frames.to_string()),
                            ("arg2", first.to_string()),
                            ("arg3", last.to_string()),
                        ],
                    ),
                    false,
                ),
                Kind::Idle,
                String::new(),
                Some(count),
            );
        } else if track.fps > 0.0 {
            Status::new(
                Kind::Ok,
                tr(
                    cx,
                    "tracking-frame-s-at-fps-tracked",
                    Some(i64::from(count)),
                    &[
                        ("arg1", general(track.fps, 6)),
                        ("arg2", track.width.to_string()),
                        ("arg3", track.height.to_string()),
                        ("arg4", first.to_string()),
                        ("arg5", last.to_string()),
                    ],
                ),
                true,
            )
        } else {
            Status::new(
                Kind::Ok,
                tr(
                    cx,
                    "tracking-frame-s-covers-the-selection",
                    Some(i64::from(count)),
                    &[("arg1", first.to_string()), ("arg2", last.to_string())],
                ),
                true,
            )
        };
        if !self.o.clip_data || self.clip.text.trim().is_empty() {
            return finish(
                main,
                Kind::Idle,
                translate(cx, "tracking-paste-the-data-the-clips").to_string(),
                Some(count),
            );
        }
        let Some(clip) = hikari_motion_data::parse(self.clip.text.as_bytes()) else {
            main.can_apply = false;
            return finish(
                main,
                Kind::Error,
                translate(cx, "tracking-this-isn-t-motion-data-a6dbd2ac").to_string(),
                Some(count),
            );
        };
        if clip.frames() != count {
            main.can_apply = false;
            let text = tr(
                cx,
                "tracking-the-clip-data-has-frame",
                Some(i64::from(clip.frames())),
                &[("arg1", count.to_string())],
            );
            return finish(main, Kind::Error, text, Some(count));
        }
        let text = tr(
            cx,
            "tracking-frame-s-moves-the-clips",
            Some(i64::from(count)),
            &[("arg1", self.relative_frame.to_string())],
        );
        finish(main, Kind::Ok, text, Some(count))
    }

    fn short_by(&self, status: &MotionStatus) -> i32 {
        (self.at.frames - status.data_frames.unwrap_or(self.at.frames)).max(0)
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

    fn apply(&mut self, cx: &mut Context<Self>) {
        for (changed, value) in self.numbers.typed(cx) {
            changed(self, value, cx);
        }
        if !self.status(cx).main.can_apply {
            return;
        }
        let Some(entity) =
            editable_session_entity(self.at.shell, cx).filter(|e| e.entity_id() == self.at.session)
        else {
            return;
        };
        let Some(mut track) = hikari_motion_data::parse(self.main.text.as_bytes()) else {
            self.failure = translate(cx, "tracking-this-isn-t-motion-data-6850763b").to_string();
            cx.notify();
            return;
        };
        let mut clip = None;
        if self.o.clip_data {
            let Some(parsed) = hikari_motion_data::parse(self.clip.text.as_bytes()) else {
                self.failure =
                    translate(cx, "tracking-this-isn-t-motion-data-a6dbd2ac").to_string();
                cx.notify();
                return;
            };
            clip = Some(parsed);
        }
        let filter = ShownLines::now(self.at.shell, cx);
        let shown = |id| filter.contains(id);
        let settings = self.settings();
        let mut options = settings.to_motion_options(self.relative_frame);
        let start = self.data_start();
        if start > 0 {
            let check = check_motion(entity.read(cx).session(), &self.at.times, 0, Some(&shown));
            let before = start - 1;
            let after = check.frames - track.frames() - before;
            if track.frames() < check.frames && after >= 0 {
                track = extend_track(&track, before, after).track;
                clip = clip.map(|c: MotionTrack| extend_track(&c, before, after).track);
            }
        }
        if let Some(clip) = clip {
            options.clip_track = Some(clip);
            options.clip = options.main.clone();
        }
        let times = self.at.times.clone();
        let result = entity.update(cx, |e, ecx| {
            e.update_session(ecx, |s| {
                apply_motion(s, &times, &track, &options, Some(&shown))
            })
        });
        if result.is_err() {
            self.failure = translate(cx, "tracking-the-data-doesn-t-cover").to_string();
            cx.notify();
            return;
        }
        save_setting(ids::TRACKING_MOTION_OPTIONS, settings.to_json(), cx);
        self.accept(cx);
    }

    fn set_relative_frame(&mut self, frame: i32, cx: &mut Context<Self>) {
        self.relative_frame = frame.clamp(1, self.at.frames.max(1));
        cx.notify();
    }

    fn set_blur_percent(&mut self, percent: i32, cx: &mut Context<Self>) {
        self.o.blur_percent = percent.clamp(0, 200);
        cx.notify();
    }

    fn set_data_start(&mut self, frame: i32, cx: &mut Context<Self>) {
        let short = self.short_by(&self.status(cx));
        self.data_start = frame.clamp(1, short + 1);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key.as_str() == "v" && (ks.modifiers.control || ks.modifiers.platform) {
            let text = clipboard_text(cx);
            let index = self.focused;
            set_field(self, index, text, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for MotionDataWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let status = self.status(cx);
        let short_by = self.short_by(&status);
        let (main_kind, main_text) = if self.failure.is_empty() {
            (status.main.kind, status.main.text.clone())
        } else {
            (Kind::Error, self.failure.clone())
        };
        let mut left = div().flex().flex_col().gap(px(10.0)).child(data_field(
            "motion-data-main",
            0,
            translate(cx, "tracking-motion-data"),
            &self.main,
            if self.o.clip_data { 150.0 } else { 236.0 },
            self.focused == 0,
            (main_kind, main_text),
            window,
            cx,
        ));
        if self.o.clip_data {
            left = left.child(data_field(
                "motion-data-clip",
                1,
                translate(cx, "tracking-clip-data"),
                &self.clip,
                110.0,
                self.focused == 1,
                (status.clip_kind, status.clip_text.clone()),
                window,
                cx,
            ));
        }

        let video_frame = self.at.first_frame + i64::from(self.relative_frame) - 1;
        let position = self.position;
        let scale = self.o.scale;
        let mut right = div()
            .mt(px(22.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                row(10.0)
                    .child(translate(cx, "tracking-relative-to-frame"))
                    .child(self.numbers.show(
                        Number {
                            id: "motion-data-frame",
                            name_id: "tracking-relative-to-frame",
                            value: self.relative_frame,
                            enabled: true,
                        },
                        Self::set_relative_frame,
                        window,
                        cx,
                    ))
                    .child(div().text_size(px(12.0)).text_color(p.muted).child(
                        SharedString::from(tr(
                            cx,
                            "tracking-of-video-frame",
                            None,
                            &[
                                ("arg1", self.at.frames.to_string()),
                                ("arg2", video_frame.to_string()),
                            ],
                        )),
                    )),
            )
            .child(rule(&p))
            .child(heading(translate(cx, "tracking-follow"), &p))
            .child(
                row(12.0)
                    .child(toggle(
                        "motion-data-position",
                        translate(cx, "tracking-position"),
                        position,
                        true,
                        &p,
                        cx,
                        |w| w.position = !w.position,
                    ))
                    .child(toggle(
                        "motion-data-absolute",
                        translate(cx, "tracking-absolute"),
                        self.o.absolute,
                        position,
                        &p,
                        cx,
                        |w| w.o.absolute = !w.o.absolute,
                    )),
            )
            .child(
                row(12.0)
                    .pl(px(24.0))
                    .child(
                        toggle(
                            "motion-data-x",
                            "x".into(),
                            self.o.x,
                            position,
                            &p,
                            cx,
                            |w| {
                                w.o.x = !w.o.x;
                                if !w.o.x && !w.o.y {
                                    w.o.y = true;
                                }
                            },
                        )
                        .aria_label(translate(cx, "tracking-position-x")),
                    )
                    .child(
                        toggle(
                            "motion-data-y",
                            "y".into(),
                            self.o.y,
                            position,
                            &p,
                            cx,
                            |w| {
                                w.o.y = !w.o.y;
                                if !w.o.x && !w.o.y {
                                    w.o.x = true;
                                }
                            },
                        )
                        .aria_label(translate(cx, "tracking-position-y")),
                    ),
            )
            .child(
                row(12.0)
                    .child(toggle(
                        "motion-data-scale",
                        translate(cx, "tracking-scale"),
                        scale,
                        true,
                        &p,
                        cx,
                        |w| w.o.scale = !w.o.scale,
                    ))
                    .child(toggle(
                        "motion-data-rotation",
                        translate(cx, "tracking-rotation"),
                        self.o.rotation,
                        true,
                        &p,
                        cx,
                        |w| w.o.rotation = !w.o.rotation,
                    ))
                    .child(toggle(
                        "motion-data-origin",
                        translate(cx, "tracking-origin"),
                        self.o.origin,
                        true,
                        &p,
                        cx,
                        |w| w.o.origin = !w.o.origin,
                    )),
            )
            .child({
                let mut blur_row = row(12.0)
                    .pl(px(24.0))
                    .child(toggle(
                        "motion-data-border",
                        translate(cx, "tracking-outline"),
                        self.o.border,
                        scale,
                        &p,
                        cx,
                        |w| w.o.border = !w.o.border,
                    ))
                    .child(toggle(
                        "motion-data-shadow",
                        translate(cx, "tracking-shadow"),
                        self.o.shadow,
                        scale,
                        &p,
                        cx,
                        |w| w.o.shadow = !w.o.shadow,
                    ))
                    .child(toggle(
                        "motion-data-blur",
                        translate(cx, "tracking-blur"),
                        self.o.blur,
                        scale,
                        &p,
                        cx,
                        |w| w.o.blur = !w.o.blur,
                    ));
                let percent = Number {
                    id: "motion-data-blur-percent",
                    name_id: "tracking-blur-factor-percent",
                    value: self.o.blur_percent,
                    enabled: scale && self.o.blur,
                };
                let percent = self
                    .numbers
                    .show(percent, Self::set_blur_percent, window, cx);
                blur_row = blur_row
                    .child(percent.w(px(84.0)))
                    .child(div().text_color(p.muted).child("%"));
                blur_row
            })
            .child(rule(&p))
            .child(heading(translate(cx, "tracking-clips"), &p))
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(px(4.0))
                    .child(toggle(
                        "motion-data-rect-clips",
                        translate(cx, "tracking-rect-clips"),
                        self.o.rect_clips,
                        true,
                        &p,
                        cx,
                        |w| w.o.rect_clips = !w.o.rect_clips,
                    ))
                    .child(toggle(
                        "motion-data-vector-clips",
                        translate(cx, "tracking-vector-clips"),
                        self.o.vector_clips,
                        true,
                        &p,
                        cx,
                        |w| w.o.vector_clips = !w.o.vector_clips,
                    ))
                    .child(toggle(
                        "motion-data-rect-to-vector",
                        translate(cx, "tracking-rect-to-vector"),
                        self.o.rect_to_vector,
                        true,
                        &p,
                        cx,
                        |w| w.o.rect_to_vector = !w.o.rect_to_vector,
                    ))
                    .child(toggle(
                        "motion-data-clips-only",
                        translate(cx, "tracking-clips-only"),
                        self.o.clips_only,
                        true,
                        &p,
                        cx,
                        |w| w.o.clips_only = !w.o.clips_only,
                    )),
            )
            .child(toggle(
                "motion-data-clip-data",
                translate(cx, "tracking-track-clips-with-other-data"),
                self.o.clip_data,
                true,
                &p,
                cx,
                |w| {
                    w.o.clip_data = !w.o.clip_data;
                    w.failure.clear();
                },
            ))
            .child(rule(&p))
            .child(toggle(
                "motion-data-bake",
                translate(cx, "tracking-bake-transforms-and-fades"),
                self.o.bake,
                true,
                &p,
                cx,
                |w| w.o.bake = !w.o.bake,
            ))
            .child(toggle(
                "motion-data-linear",
                tr(
                    cx,
                    "tracking-one-line-with-and",
                    None,
                    &[("arg1", "\\move".to_owned()), ("arg2", "\\t".to_owned())],
                )
                .into(),
                self.o.linear,
                true,
                &p,
                cx,
                |w| w.o.linear = !w.o.linear,
            ))
            .child(toggle(
                "motion-data-extrapolate",
                translate(cx, "tracking-extrapolate-past-the-data"),
                self.o.extrapolate,
                self.o.extrapolate || short_by > 0,
                &p,
                cx,
                |w| w.o.extrapolate = !w.o.extrapolate,
            ));
        if self.o.extrapolate {
            right = right.child(
                row(6.0)
                    .pl(px(24.0))
                    .child(translate(cx, "tracking-data-starts-at-frame"))
                    .child(self.numbers.show(
                        Number {
                            id: "motion-data-start",
                            name_id: "tracking-data-starts-at-frame",
                            value: self.data_start,
                            enabled: true,
                        },
                        Self::set_data_start,
                        window,
                        cx,
                    )),
            );
        }

        div()
            .id("motion-data")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_row()
            .gap(px(24.0))
            .child(left)
            .child(right)
    }
}

impl DialogContent for MotionDataWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let leading = div()
            .text_size(px(12.0))
            .text_color(p.muted)
            .child(SharedString::from(frames_label(&self.at, cx)));
        vec![leading.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let enabled = self.status(cx).main.can_apply;
        let apply = push_button(
            "motion-data-apply",
            translate(cx, "tracking-apply"),
            true,
            enabled,
            &p,
        )
        .track_focus(&self.apply_focus)
        .when(enabled, |b| {
            b.on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
        });
        let cancel = push_button(
            "motion-data-cancel",
            translate(cx, "tracking-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens "Apply motion data" when a video is open and lines are selected.
pub fn open_motion_data(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if let Some(open) = open_dialog(shell, ToolDialog::MotionData, cx) {
        open.raise(cx);
        return true;
    }
    commit_typed_text(shell, cx);
    let Some(at) = opening(shell, cx) else {
        return false;
    };
    let o = MotionSettings::from_json(&settings_text(ids::TRACKING_MOTION_OPTIONS, cx));
    let clipboard = clipboard_text(cx);
    let data = if hikari_motion_data::parse(clipboard.as_bytes()).is_some() {
        clipboard
    } else {
        String::new()
    };
    let relative_frame = at
        .current_frame
        .filter(|f| *f >= at.first_frame && *f < at.first_frame + i64::from(at.frames))
        .map_or(1, |f| (f - at.first_frame + 1) as i32);
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| {
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|h| h.0.clone())
            .map(|ws| {
                cx.observe(&ws, |this: &mut MotionDataWindow, _, cx| {
                    if editable_session_entity(this.at.shell, cx).map(|e| e.entity_id())
                        != Some(this.at.session)
                    {
                        this.reject(cx);
                    }
                })
            });
        MotionDataWindow {
            numbers: NumberBoxes::default(),
            focus: cx.focus_handle(),
            apply_focus: cx.focus_handle().tab_stop(true),
            handle: handle.clone(),
            main: DataField {
                text: data,
                load_error: String::new(),
            },
            clip: DataField::default(),
            focused: 0,
            relative_frame,
            position: o.x || o.y,
            o: MotionSettings {
                x: o.x || !o.y,
                y: o.y || !o.x,
                ..o
            },
            data_start: 1,
            failure: String::new(),
            at,
            _workspace: workspace,
        }
    });
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new("motionData", translate(cx, "tracking-apply-motion-data"));
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).apply_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.apply(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::MotionData, opened, cx);
    true
}

/// qt-final `ExtendTrackingWindow`: extrapolates frame-by-frame tracked lines.
pub struct ExtendTrackingWindow {
    numbers: NumberBoxes<Self>,
    focus: FocusHandle,
    extend_focus: FocusHandle,
    handle: DialogHandle,
    at: Opening,
    frames: i32,
    after: bool,
    origin: bool,
    failure: String,
    menu_at: Option<Point<Pixels>>,
    combo_cell: BoundsCell,
    _workspace: Option<Subscription>,
}

impl Focusable for ExtendTrackingWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ExtendTrackingWindow {
    fn extend_at(&self) -> ExtendAt {
        if self.after {
            ExtendAt::End
        } else {
            ExtendAt::Start
        }
    }

    fn status(&self, cx: &App) -> Status {
        let Some(entity) = editable_session_entity(self.at.shell, cx) else {
            return Status::idle();
        };
        let session = entity.read(cx).session();
        let filter = ShownLines::now(self.at.shell, cx);
        let shown = |id| filter.contains(id);
        let fits = match check_extend(
            session,
            &self.at.times,
            self.frames,
            self.extend_at(),
            Some(&shown),
        ) {
            Ok(fits) => fits,
            Err(failure) => {
                return Status::new(
                    Kind::Error,
                    extend_problem_text(failure, self.frames, cx),
                    false,
                );
            }
        };
        let lines = session
            .document()
            .lines()
            .filter(|l| session.selection().selected.contains(&l.id) && shown(l.id) && !l.comment)
            .count();
        let position = position_fit(&fits);
        let mut text = tr(
            cx,
            "tracking-fits-position-scale-and-rotation",
            Some(lines as i64),
            &[
                ("arg1", position.degree().to_string()),
                ("arg2", general(position.rmse, 2)),
            ],
        );
        if worst_confidence(&fits) == FitConfidence::Good {
            return Status::new(Kind::Ok, text, true);
        }
        let (series, worst) = worst_fit(&fits);
        text.push(' ');
        text.push_str(&tr(
            cx,
            "tracking-fits-poorly-error-check-the",
            None,
            &[
                ("arg1", series_name(series, cx).to_string()),
                ("arg2", general(worst.rmse, 2)),
            ],
        ));
        Status::new(Kind::Warning, text, true)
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

    fn extend(&mut self, cx: &mut Context<Self>) {
        for (changed, value) in self.numbers.typed(cx) {
            changed(self, value, cx);
        }
        if !self.status(cx).can_apply {
            return;
        }
        let Some(entity) =
            editable_session_entity(self.at.shell, cx).filter(|e| e.entity_id() == self.at.session)
        else {
            return;
        };
        let times = self.at.times.clone();
        let filter = ShownLines::now(self.at.shell, cx);
        let shown = |id| filter.contains(id);
        let (frames, at, origin) = (self.frames, self.extend_at(), self.origin);
        let result = entity.update(cx, |e, ecx| {
            e.update_session(ecx, |s| {
                extend_tracked_lines(s, &times, frames, at, origin, Some(&shown))
            })
        });
        if let Err(failure) = result {
            self.failure = extend_problem_text(failure, frames, cx);
            cx.notify();
            return;
        }
        let saved = ExtendTrackingOptions {
            frames,
            after: self.after,
            origin,
        };
        save_setting(ids::TRACKING_EXTEND_OPTIONS, saved.to_json(), cx);
        self.accept(cx);
    }

    fn set_frames(&mut self, frames: i32, cx: &mut Context<Self>) {
        self.frames = frames.clamp(1, 999);
        self.failure.clear();
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key.as_str() == "escape" && self.menu_at.is_some() {
            self.menu_at = None;
            cx.notify();
            cx.stop_propagation();
        }
    }
}

impl Render for ExtendTrackingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let status = self.status(cx);
        let (kind, text) = if self.failure.is_empty() {
            (status.kind, status.text.clone())
        } else {
            (Kind::Error, self.failure.clone())
        };
        let at_names = [
            translate(cx, "tracking-before-the-first-line"),
            translate(cx, "tracking-after-the-last-line"),
        ];
        let at_ix = usize::from(self.after);
        let cell = self.combo_cell.clone();
        let mut body = div()
            .id("extend-tracking")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .w(px(380.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                row(10.0).child(translate(cx, "tracking-add")).child(
                    row(6.0)
                        .child(self.numbers.show(
                            Number {
                                id: "extend-tracking-frames",
                                name_id: "tracking-frames-to-add",
                                value: self.frames,
                                enabled: true,
                            },
                            Self::set_frames,
                            window,
                            cx,
                        ))
                        .child(translate(cx, "tracking-frames-00d2b19d"))
                        .child(
                            combo_box(
                                "extend-tracking-at",
                                at_names[at_ix].clone(),
                                170.0,
                                self.menu_at.is_some(),
                                &p,
                            )
                            .role(gpui::accesskit::Role::ComboBox)
                            .aria_label(translate(cx, "tracking-where-to-add-them"))
                            .relative()
                            .child(bounds_probe(self.combo_cell.clone(), None))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.menu_at = Some(below(cell.get()));
                                    cx.notify();
                                },
                            )),
                        ),
                ),
            )
            .child(toggle(
                "extend-tracking-origin",
                tr(
                    cx,
                    "tracking-move-the-origin",
                    None,
                    &[("arg1", "\\org".to_owned())],
                )
                .into(),
                self.origin,
                true,
                &p,
                cx,
                |w| w.origin = !w.origin,
            ))
            .child(status_row(kind, text, window, cx).w(px(380.0)));

        if let Some(at) = self.menu_at {
            let entries = at_names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let mut e = MenuEntry::new(n.clone());
                    e.checked = Some(i == at_ix);
                    e
                })
                .collect();
            let this = cx.entity().downgrade();
            let close = this.clone();
            body = body.child(popup_menu(
                "extend-tracking-at-menu",
                at,
                entries,
                Rc::new(move |ix, _, cx| {
                    let _ = this.update(cx, |w, cx| {
                        w.after = ix == 1;
                        w.failure.clear();
                        cx.notify();
                    });
                }),
                None,
                Rc::new(move |_, cx| {
                    let _ = close.update(cx, |w, cx| {
                        w.menu_at = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }
        body
    }
}

impl DialogContent for ExtendTrackingWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let leading = div()
            .text_size(px(12.0))
            .text_color(p.muted)
            .child(SharedString::from(frames_label(&self.at, cx)));
        vec![leading.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let enabled = self.status(cx).can_apply;
        let extend = push_button(
            "extend-tracking-apply",
            translate(cx, "tracking-extend"),
            true,
            enabled,
            &p,
        )
        .track_focus(&self.extend_focus)
        .when(enabled, |b| {
            b.on_click(cx.listener(|this, _, _, cx| this.extend(cx)))
        });
        let cancel = push_button(
            "extend-tracking-cancel",
            translate(cx, "tracking-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![extend.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens "Extend tracked lines" when a video is open and lines are selected.
pub fn open_extend_tracking(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if let Some(open) = open_dialog(shell, ToolDialog::ExtendTracking, cx) {
        open.raise(cx);
        return true;
    }
    commit_typed_text(shell, cx);
    let Some(at) = opening(shell, cx) else {
        return false;
    };
    let o = ExtendTrackingOptions::from_json(&settings_text(ids::TRACKING_EXTEND_OPTIONS, cx));
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| {
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|h| h.0.clone())
            .map(|ws| {
                cx.observe(&ws, |this: &mut ExtendTrackingWindow, _, cx| {
                    if editable_session_entity(this.at.shell, cx).map(|e| e.entity_id())
                        != Some(this.at.session)
                    {
                        this.reject(cx);
                    }
                })
            });
        ExtendTrackingWindow {
            numbers: NumberBoxes::default(),
            focus: cx.focus_handle(),
            extend_focus: cx.focus_handle().tab_stop(true),
            handle: handle.clone(),
            at,
            frames: o.frames,
            after: o.after,
            origin: o.origin,
            failure: String::new(),
            menu_at: None,
            combo_cell: Rc::new(Cell::new(Bounds::default())),
            _workspace: workspace,
        }
    });
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new(
        "extendTracking",
        translate(cx, "tracking-extend-tracked-lines"),
    );
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).extend_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.extend(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::ExtendTracking, opened, cx);
    true
}

fn revert_motion_data(shell: WindowId, cx: &mut App) -> Result<(), String> {
    commit_typed_text(shell, cx);
    let refused = || translate(cx, "tracking-no-selected-line-has-motion").to_string();
    let Some(entity) = editable_session_entity(shell, cx) else {
        return Err(refused());
    };
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    let done = entity.update(cx, |e, ecx| {
        e.update_session(ecx, |s| revert_motion(s, Some(&shown)))
    });
    done.map_err(|_| translate(cx, "tracking-no-selected-line-has-motion").to_string())
}

fn extrapolate_selected_moves(shell: WindowId, cx: &mut App) -> Result<String, String> {
    commit_typed_text(shell, cx);
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    let changed = editable_session_entity(shell, cx).and_then(|entity| {
        entity
            .update(cx, |e, ecx| {
                e.update_session(ecx, |s| extrapolate_moves(s, Some(&shown)))
            })
            .ok()
    });
    match changed {
        Some(lines) => Ok(tr(
            cx,
            "tracking-extrapolated-move-on-line-s",
            Some(i64::from(lines)),
            &[],
        )),
        None => Err(translate(cx, "tracking-no-selected-line-has-a").to_string()),
    }
}

fn copy_motion_data(shell: WindowId, cx: &mut App) -> Result<String, String> {
    commit_typed_text(shell, cx);
    let (Some(entity), Some(times)) = (editable_session_entity(shell, cx), motion_times(shell, cx))
    else {
        return Err(translate(cx, "tracking-open-a-video-first-motion").to_string());
    };
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    let track = derive_motion(entity.read(cx).session(), &times, Some(&shown)).map_err(|f| {
        let row = vec![("arg1", f.row.to_string())];
        match f.problem {
            hikari_motion_data::DeriveProblem::TooFewLines => {
                translate(cx, "tracking-select-two-or-more-lines-770875cd").to_string()
            }
            hikari_motion_data::DeriveProblem::NotFrameByFrame => {
                tr(cx, "tracking-line-doesn-t-follow-on", None, &row)
            }
            hikari_motion_data::DeriveProblem::NoPosition => {
                tr(cx, "tracking-line-has-no-pos-or", None, &row)
            }
        }
    })?;
    let text = String::from_utf8_lossy(&hikari_motion_data::write(&track)).into_owned();
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    Ok(tr(
        cx,
        "tracking-copied-frame-s-of-motion",
        Some(i64::from(track.frames())),
        &[],
    ))
}

pub(crate) fn when_video_and_editing(cx: &App) -> CommandAvailability {
    let has_video = media_session_in(active_shell(cx), cx)
        .is_some_and(|media| media.read(cx).timeline().video().is_some());
    if has_video {
        when_editing(cx)
    } else {
        CommandAvailability::Disabled(Some("main-window-open-a-video-first"))
    }
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler("GLOBAL_APPLY_MOTION_DATA", |_args, window, cx| {
        let opened = window.is_some_and(|w| open_motion_data(w, cx));
        Ok(json!({ "opened": opened }))
    });
    reg.register_handler("GLOBAL_EXTEND_TRACKED_LINES", |_args, window, cx| {
        let opened = window.is_some_and(|w| open_extend_tracking(w, cx));
        Ok(json!({ "opened": opened }))
    });
    reg.register_handler("GLOBAL_REVERT_MOTION_DATA", |_args, window, cx| {
        let shell = shell_for("GLOBAL_REVERT_MOTION_DATA", window.as_deref(), cx)?;
        let reverted = revert_motion_data(shell, cx);
        if let Err(failure) = &reverted {
            crate::blur_glow_window::toast(false, failure.clone(), cx);
        }
        Ok(json!({ "reverted": reverted.is_ok() }))
    });
    reg.register_handler("GLOBAL_COPY_MOTION_DATA", |_args, window, cx| {
        let shell = shell_for("GLOBAL_COPY_MOTION_DATA", window.as_deref(), cx)?;
        let copied = copy_motion_data(shell, cx);
        let ok = copied.is_ok();
        crate::blur_glow_window::toast(ok, copied.unwrap_or_else(|e| e), cx);
        Ok(json!({ "copied": ok }))
    });
    reg.register_handler("GLOBAL_EXTRAPOLATE_MOVE", |_args, window, cx| {
        let shell = shell_for("GLOBAL_EXTRAPOLATE_MOVE", window.as_deref(), cx)?;
        let extrapolated = extrapolate_selected_moves(shell, cx);
        let ok = extrapolated.is_ok();
        crate::blur_glow_window::toast(ok, extrapolated.unwrap_or_else(|e| e), cx);
        Ok(json!({ "extrapolated": ok }))
    });
    for id in ["GLOBAL_EXTRAPOLATE_MOVE", "GLOBAL_REVERT_MOTION_DATA"] {
        reg.set_availability(id, when_editing);
    }
    for id in [
        "GLOBAL_APPLY_MOTION_DATA",
        "GLOBAL_PERSPECTIVE_TRACKING",
        "GLOBAL_COPY_MOTION_DATA",
        "GLOBAL_COPY_POWER_PIN_TRACK",
        "GLOBAL_EXTEND_TRACKED_LINES",
    ] {
        reg.set_availability(id, when_video_and_editing);
    }
}
