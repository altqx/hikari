use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    IntoElement, KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Task, WeakEntity,
    Window, div, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, INDICATOR, LABEL_SPACING, ScrollBar, Segment,
    SegmentedButtons, rgba,
};
use hikari_shell::{
    CommandRegistry, I18nEntity, LocaleChanged, LocaleDirectionExt as _, MediaSessionChanged,
    MediaSessionEntity, MediaSessionHandle, PanelDescriptor, PanelRegistration, WorkspaceHandle,
    active_settings_window, program_direction,
};
use hikari_tools::shift_times::{ShiftOutcome, ShiftTimesSettings};
use hikari_tools::timebase::LegacyTimebase;
use hikari_tools::{ShiftPreview, ShiftTool};

use crate::shift_parts::{
    ShiftLines, ShiftPresetBar, beside_scrolled, count_text, measure_width, shift_need,
    shift_preview, text, text_with,
};
use crate::shift_times_state::{
    AudioMarks, ShiftTimesStateEntity, audio_mark, has_exact_timebase, preview_shift, run_shift,
    shift_target, shift_times_state,
};
use crate::time_field::{TimeField, TimeFieldChanged};
use crate::timing_assistant::{parse_time, text_width, time_text};
use crate::timing_postprocessor_panel::settings_window;

pub const SHIFT_TIMES_PANEL_NAME: &str = "timing";
pub const SHIFT_TIMES_HOTKEY_COMMAND_ID: &str = "GLOBAL_SHIFT_TIMES";
pub const TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID: &str = "GLOBAL_TIMING_POSTPROCESSOR";
pub const SHOW_SHIFT_TIMES_COMMAND_ID: &str = "GLOBAL_SHOW_SHIFT_TIMES";
pub const SHOW_TIMING_POSTPROCESSOR_COMMAND_ID: &str = "GLOBAL_SHOW_TIMING_POSTPROCESSOR";

const REFRESH_DELAY: Duration = Duration::from_millis(120);
const GAP: f32 = 8.0;
const WIDE: f32 = 640.0;
const WIDE_FORM: f32 = 420.0;
const LEAST_FORM: f32 = 160.0;
const LEAST_PREVIEW: f32 = 200.0;
const PREVIEW_WITHOUT_ROWS: f32 = 76.0;
const BESIDE_CHECK_BOX_LABEL: f32 =
    CHECK_BOX_PADDING + INDICATOR + LABEL_SPACING + CHECK_BOX_PADDING;
const CHECK_BOX_PADDING: f32 = 6.0;

fn first_frame_ms(media: &MediaSessionEntity) -> Option<i64> {
    let tl = media.timeline();
    if !tl.has_exact_timebase() || tl.timecodes().frame_count() <= 0 {
        return None;
    }
    let (start, end) = tl.frame_bounds_ms(0)?;
    (end > start).then_some(end - start)
}

/// Whether [`build_shift_timebase`] gives one, without building its table of every frame.
pub(crate) fn has_shift_timebase(media: &MediaSessionEntity) -> bool {
    first_frame_ms(media).is_some()
}

pub(crate) fn build_shift_timebase(media: Option<&MediaSessionEntity>) -> Option<LegacyTimebase> {
    let media = media?;
    let fps = 1000.0 / first_frame_ms(media)? as f64;
    let tl = media.timeline();
    let pts = (0..tl.timecodes().frame_count())
        .map(|frame| tl.ms_at_frame(frame).unwrap_or(0) as i32)
        .collect();
    Some(LegacyTimebase::new(pts, fps))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShiftBy {
    Amount,
    Video,
    AudioMark,
}

impl ShiftBy {
    fn of(settings: &ShiftTimesSettings) -> Self {
        if settings.move_to_video_time {
            Self::Video
        } else if settings.move_to_audio_time {
            Self::AudioMark
        } else {
            Self::Amount
        }
    }
}

/// qt-final's `ShiftTimesPanel`: how to shift the lines, and what that would change.
pub struct ShiftTimesPanel {
    window: WindowId,
    focus: FocusHandle,
    i18n: Entity<I18nEntity>,
    state: Entity<ShiftTimesStateEntity>,
    presets: Entity<ShiftPresetBar>,
    lines: Entity<ShiftLines>,
    amount: Entity<TimeField>,
    preview: Result<ShiftPreview, SharedString>,
    target_ms: Option<i32>,
    message: Option<SharedString>,
    exact: bool,
    stale: bool,
    refreshing: Option<Task<()>>,
    form_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    session: Option<Subscription>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct ShiftTimesPanels(HashMap<WindowId, WeakEntity<ShiftTimesPanel>>);

impl Global for ShiftTimesPanels {}

/// Runs the active window's Shift times on the active document; its panel shows a failure.
pub fn run_shift_times(cx: &mut App) -> Result<ShiftOutcome, SharedString> {
    let window = active_settings_window(cx);
    let panel = cx
        .try_global::<ShiftTimesPanels>()
        .and_then(|panels| panels.0.get(&window)?.upgrade());
    match panel {
        Some(panel) => panel.update(cx, |panel, cx| panel.apply(cx)),
        None => run_shift(ShiftTool::Shift, window, cx),
    }
}

pub(crate) fn focus_grid(window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(
        "GLOBAL_SHOW_GRID",
        &serde_json::Value::Null,
        Some(window),
        cx,
    );
}

fn has_video(cx: &App) -> bool {
    cx.try_global::<MediaSessionHandle>()
        .is_some_and(|media| media.0.read(cx).current_frame().is_some())
}

impl ShiftTimesPanel {
    pub fn new(
        window_id: WindowId,
        state: Entity<ShiftTimesStateEntity>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let presets = cx.new(|cx| {
            ShiftPresetBar::new(ShiftTool::Shift, i18n.clone(), state.clone(), window, cx)
        });
        let (read, write) = (state.clone(), state.clone());
        let lines = cx.new(|cx| {
            ShiftLines::new(
                i18n.clone(),
                move |cx| {
                    let settings = read.read(cx).state().settings();
                    let styles = String::from_utf8_lossy(&settings.styles).into_owned();
                    (settings.which_lines, styles)
                },
                move |which, styles, cx| {
                    write.update(cx, |state, cx| {
                        state.change(cx, |state| {
                            state.update_settings(|settings, _, _| {
                                settings.which_lines = which;
                                settings.styles = styles.into_bytes();
                            });
                        });
                    });
                },
                window,
                cx,
            )
        });
        let amount = cx.new(|cx| TimeField::new(window, cx));
        let mut subs = vec![
            cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| this.schedule(cx)),
            cx.subscribe(&amount, |this, _, _: &TimeFieldChanged, cx| {
                this.take_amount(cx)
            }),
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.show_amount(window, cx);
                this.lines.update(cx, |_, cx| cx.notify());
                this.schedule(cx);
            }),
            cx.observe_global::<AudioMarks>(Self::schedule),
        ];
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&workspace, |this, _, cx| {
                this.watch_session(cx);
                this.schedule(cx);
            }));
        }
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&media, |this, _, event: &MediaSessionChanged, cx| {
                    let follows_video = ShiftBy::of(this.settings(cx)) == ShiftBy::Video;
                    if event.timeline_changed || (event.frame_changed && follows_video) {
                        this.schedule(cx);
                    }
                }),
            );
        }
        let panel = cx.entity().downgrade();
        cx.default_global::<ShiftTimesPanels>()
            .0
            .insert(window_id, panel);
        let mut this = Self {
            window: window_id,
            focus: cx.focus_handle(),
            i18n,
            state,
            presets,
            lines,
            amount,
            preview: Ok(ShiftPreview::default()),
            target_ms: None,
            message: None,
            exact: false,
            stale: true,
            refreshing: None,
            form_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            width: Rc::default(),
            session: None,
            _subs: subs,
        };
        this.watch_session(cx);
        this.show_amount(window, cx);
        this
    }

    fn settings<'a>(&self, cx: &'a App) -> &'a ShiftTimesSettings {
        self.state.read(cx).state().settings()
    }

    fn edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut ShiftTimesSettings)) {
        self.state.update(cx, |state, cx| {
            state.change(cx, |state| {
                state.update_settings(|settings, _, _| edit(settings));
            });
        });
    }

    fn show_amount(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings(cx);
        let frames = settings.by_frames;
        let shown = if frames {
            settings.frames.to_string()
        } else {
            time_text(settings.time_ms)
        };
        self.amount
            .update(cx, |field, cx| field.show(&shown, frames, window, cx));
    }

    fn take_amount(&mut self, cx: &mut Context<Self>) {
        let typed = self.amount.read(cx).text(cx);
        let settings = self.settings(cx);
        if settings.by_frames {
            let frames: i32 = typed.parse().unwrap_or(0);
            if frames != settings.frames {
                self.edit(cx, |settings| settings.frames = frames);
            }
        } else if let Some(ms) = parse_time(&typed)
            && ms != settings.time_ms
        {
            self.edit(cx, |settings| settings.time_ms = ms);
        }
    }

    fn watch_session(&mut self, cx: &mut Context<Self>) {
        let session = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|workspace| workspace.0.read(cx).active_session_entity());
        self.session = session.map(|session| cx.observe(&session, |this, _, cx| this.schedule(cx)));
    }

    /// Works out the changes again once the panel is drawn and no more edits came for a moment,
    /// so a hidden panel costs nothing.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        self.refreshing = None;
        cx.notify();
    }

    fn refresh_when_shown(&mut self, cx: &mut Context<Self>) {
        if !self.stale || self.refreshing.is_some() {
            return;
        }
        self.refreshing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        self.refreshing = None;
        self.exact = has_exact_timebase(cx);
        self.preview = preview_shift(ShiftTool::Shift, self.window, cx);
        self.target_ms = shift_target(self.window, cx);
        cx.notify();
    }

    fn changed(&self) -> usize {
        self.preview.as_ref().map_or(0, |preview| preview.changed)
    }

    fn apply(&mut self, cx: &mut Context<Self>) -> Result<ShiftOutcome, SharedString> {
        let outcome = run_shift(ShiftTool::Shift, self.window, cx);
        self.message = outcome.as_ref().err().cloned();
        self.refresh(cx);
        outcome
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let held = &keys.modifiers;
        match keys.key.as_str() {
            "enter" if held.control && !held.shift && !held.alt => {
                self.take_amount(cx);
                if self.changed() > 0 {
                    let _ = self.apply(cx);
                }
            }
            "escape" if !held.modified() => focus_grid(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choices(
        &self,
        id: &'static str,
        label: &str,
        segments: Vec<Segment>,
        current: usize,
        cx: &mut Context<Self>,
        choose: fn(&mut ShiftTimesSettings, usize),
    ) -> SegmentedButtons {
        let weak = cx.entity().downgrade();
        SegmentedButtons::new(id, segments, current)
            .aria_label(text(label, cx))
            .on_activate(move |index, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.edit(cx, |settings| choose(settings, index));
                });
            })
    }

    fn shift_by(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let by = ShiftBy::of(self.settings(cx));
        let segments = vec![
            Segment::new(text("time-shift-amount", cx)),
            Segment::new(text("time-shift-to-video", cx))
                .tip(text("time-shift-moves-the-active-line-to-0b861fe2", cx))
                .enabled(has_video(cx) || by == ShiftBy::Video),
            Segment::new(text("time-shift-to-audio-mark", cx))
                .tip(text("time-shift-moves-the-active-line-to-73dcb9fd", cx))
                .enabled(audio_mark(self.window, cx).is_some() || by == ShiftBy::AudioMark),
        ];
        self.choices(
            "shift-by",
            "time-shift-shift-by",
            segments,
            by as usize,
            cx,
            |settings, index| {
                settings.move_to_video_time = index == ShiftBy::Video as usize;
                settings.move_to_audio_time = index == ShiftBy::AudioMark as usize;
            },
        )
        .wraps_labels()
    }

    fn amount_row(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (f32, impl IntoElement + use<>) {
        let units = self.choices(
            "shift-unit",
            "time-shift-unit",
            segments(&["time-shift-time", "time-shift-frames"], cx),
            usize::from(self.settings(cx).by_frames),
            cx,
            |settings, index| settings.by_frames = index == 1,
        );
        let least_width = GAP + units.least_width(window);
        let row = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(GAP))
            .child(div().flex_1().min_w_0().child(self.amount.clone()))
            .child(div().flex_shrink_0().child(units));
        (least_width, row)
    }

    fn end_times(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let items = [
            "time-shift-leave-as-they-are",
            "time-shift-fix-overlaps",
            "time-shift-recalculate-from-text-length",
        ];
        let items = items.map(|key| text(key, cx)).to_vec();
        let current = usize::try_from(self.settings(cx).correct_end_times).ok();
        ComboBox::new("shift-end-times", items, current)
            .aria_label(text("time-shift-end-times", cx))
            .on_select(move |index, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.edit(cx, |settings| settings.correct_end_times = index as i32);
                });
            })
    }

    fn check_box(
        &self,
        id: &'static str,
        label: SharedString,
        checked: bool,
        cx: &mut Context<Self>,
        set: fn(&mut ShiftTimesSettings, bool),
    ) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        div().flex().flex_row_for(program_direction(cx)).child(
            CheckBox::new(id, label)
                .checked(checked)
                .on_toggle(move |on, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.edit(cx, |settings| set(settings, on));
                    });
                }),
        )
    }

    /// The rows with a label, and the width below which they are cut off.
    fn fields(&self, window: &Window, cx: &mut Context<Self>) -> (f32, impl IntoElement + use<>) {
        const LABELS: [&str; 7] = [
            "time-shift-shift-by",
            "time-shift-move",
            "time-shift-amount",
            "time-shift-direction",
            "time-shift-lines",
            "time-shift-times",
            "time-shift-end-times",
        ];
        let settings = self.settings(cx).clone();
        let by = ShiftBy::of(&settings);
        let moves_line = by != ShiftBy::Amount;
        let amount_label = if moves_line {
            "time-shift-plus"
        } else {
            LABELS[2]
        };
        let label_width = LABELS
            .iter()
            .filter(|key| moves_line || **key != LABELS[1])
            .map(|key| {
                if *key == LABELS[2] {
                    amount_label
                } else {
                    *key
                }
            })
            .map(|key| f32::from(text_width(window, &text(key, cx), false, cx)))
            .fold(0.0, f32::max);
        let muted = rgba(ControlColours::active(cx).muted);
        let dir = program_direction(cx);
        let row = |label: Option<&str>, field: gpui::AnyElement, cx: &App| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(GAP))
                .child(
                    div()
                        .w(px(label_width))
                        .flex_shrink_0()
                        .text_color(muted)
                        .children(label.map(|key| text(key, cx))),
                )
                .child(div().flex_1().min_w_0().child(field))
        };
        let (units_width, amount) = self.amount_row(window, cx);
        let least_field = Cell::new(units_width);
        let hug = |strip: SegmentedButtons| {
            least_field.set(least_field.get().max(strip.least_width(window)));
            div()
                .flex()
                .flex_row_for(dir)
                .child(strip)
                .into_any_element()
        };
        let need = |id: &'static str, reason: &str, cx: &App| {
            shift_need(
                id,
                reason,
                "time-shift-open-video",
                "open-video",
                "GLOBAL_OPEN_VIDEO",
                cx,
            )
            .into_any_element()
        };

        let shift_by = self.shift_by(cx).into_any_element();
        let which_edge = moves_line.then(|| {
            hug(self.choices(
                "shift-move-which",
                "time-shift-move-the-active-line-s",
                segments(&["time-shift-start", "time-shift-end"], cx),
                usize::from(!settings.from_start_time),
                cx,
                |settings, index| settings.from_start_time = index == 0,
            ))
        });
        let target = self
            .target_ms
            .filter(|ms| moves_line && *ms >= 0)
            .map(|ms| {
                let key = if by == ShiftBy::Video {
                    "time-shift-to-the-video-at"
                } else {
                    "time-shift-to-the-audio-mark-at"
                };
                div()
                    .child(text_with(key, time_text(ms), cx))
                    .into_any_element()
            });
        let frames_need = (settings.by_frames && !self.exact)
            .then(|| need("shift-frames-need", "time-shift-frames-need-a-video", cx));
        let direction = hug(self.choices(
            "shift-direction",
            "time-shift-direction",
            segments(&["time-shift-later", "time-shift-earlier"], cx),
            usize::from(!settings.forward),
            cx,
            |settings, index| settings.forward = index == 0,
        ));
        let times = hug(self.choices(
            "shift-which-times",
            "time-shift-times",
            segments(
                &["time-shift-both", "time-shift-start", "time-shift-end"],
                cx,
            ),
            usize::try_from(settings.which_times).unwrap_or(0),
            cx,
            |settings, index| settings.which_times = index as i32,
        ));
        let end_times = self.end_times(cx).into_any_element();
        let end_need = (settings.correct_end_times > 0 && !self.exact)
            .then(|| need("shift-end-need", "time-shift-needs-a-video", cx));
        let lines = div()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(GAP))
            .child(
                div()
                    .w(px(label_width))
                    .pt(px(6.0))
                    .flex_shrink_0()
                    .text_color(muted)
                    .child(text(LABELS[4], cx)),
            )
            .child(div().flex_1().min_w_0().child(self.lines.clone()));
        let rows = div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(row(Some(LABELS[0]), shift_by, cx))
            .children(which_edge.map(|edge| row(Some(LABELS[1]), edge, cx)))
            .children(target.map(|target| row(None, target, cx)))
            .child(row(Some(amount_label), amount.into_any_element(), cx))
            .children(frames_need.map(|need| row(None, need, cx)))
            .child(row(Some(LABELS[3]), direction, cx))
            .child(lines)
            .child(row(Some(LABELS[5]), times, cx))
            .child(row(Some(LABELS[6]), end_times, cx))
            .children(end_need.map(|need| row(None, need, cx)));
        (label_width + GAP + least_field.get(), rows)
    }

    fn form(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let settings = self.settings(cx);
        let (tag_times, center_times) = (settings.tag_times, settings.center_times);
        let mut tags = FluentArgs::new();
        for (arg, tag) in [("arg1", "\\move"), ("arg2", "\\t"), ("arg3", "\\fad")] {
            tags.set(arg, tag);
        }
        let tags_label: SharedString = crate::with_app_i18n(cx, |rt| {
            rt.format("time-shift-move-tag-times-too", &tags).into()
        });
        let center_label = text("time-shift-centre-times-within-frames", cx);
        let center_need = (center_times && !self.exact).then(|| {
            shift_need(
                "shift-center-need",
                "time-shift-needs-a-video",
                "time-shift-open-video",
                "open-video",
                "GLOBAL_OPEN_VIDEO",
                cx,
            )
        });
        let (least_fields, fields) = self.fields(window, cx);
        let least_width = [&tags_label, &center_label]
            .map(|label| BESIDE_CHECK_BOX_LABEL + f32::from(text_width(window, label, false, cx)))
            .into_iter()
            .fold(least_fields, f32::max);
        let dir = program_direction(cx);
        let content = div()
            .flex_1()
            .min_w(px(least_width + 2.0 * GAP))
            .p(px(GAP))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(self.presets.clone())
            .child(fields)
            .child(self.check_box(
                "shift-tag-times",
                tags_label,
                tag_times,
                cx,
                |settings, on| settings.tag_times = on,
            ))
            .child(self.check_box(
                "shift-center-times",
                center_label,
                center_times,
                cx,
                |settings, on| settings.center_times = on,
            ))
            .children(center_need);
        div()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("shift-form")
                    .min_h_0()
                    .overflow_x_hidden()
                    .overflow_y_scroll()
                    .track_scroll(&self.form_scroll)
                    .when(dir.is_rtl(), |form| {
                        form.flex().flex_row_for(dir).items_start()
                    })
                    .child(content),
            )
            .child(beside_scrolled(
                ScrollBar::vertical("shift-form-bar", &self.form_scroll),
                dir,
            ))
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let changed = self.changed();
        let label = if changed == 0 {
            text("time-shift-shift", cx)
        } else {
            count_text("time-shift-shift-line-s", changed, cx)
        };
        let step = text("time-shift-shift-times", cx).to_string();
        let message = self
            .message
            .clone()
            .map(|message| div().mx(px(GAP)).text_color(rgba(c.danger)).child(message));
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .children(message)
            .child(
                div()
                    .m(px(GAP))
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(GAP))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgba(c.muted))
                            .child(text_with("time-shift-one-undo-step", step, cx)),
                    )
                    .child(
                        Button::new("shift-apply", label)
                            .primary()
                            .disabled(changed == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.apply(cx);
                            })),
                    ),
            )
    }
}

fn segments(keys: &[&str], cx: &App) -> Vec<Segment> {
    keys.iter().map(|key| Segment::new(text(key, cx))).collect()
}

impl EventEmitter<PanelEvent> for ShiftTimesPanel {}

impl Focusable for ShiftTimesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for ShiftTimesPanel {
    fn panel_name(&self) -> &'static str {
        SHIFT_TIMES_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(SHIFT_TIMES_PANEL_NAME);
        state.info = PanelInfo::panel(serde_json::Value::Null);
        state
    }
}

impl Panel for ShiftTimesPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(
            self.i18n
                .read(cx)
                .get("time-shift-shift-times")
                .into_owned(),
        )
    }
}

impl Render for ShiftTimesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_when_shown(cx);
        let c = ControlColours::active(cx);
        let settings = self.settings(cx);
        let by_frames = settings.by_frames;
        let amount_label = match ShiftBy::of(settings) {
            ShiftBy::Amount => "time-shift-amount",
            ShiftBy::Video | ShiftBy::AudioMark => "time-shift-plus",
        };
        let amount_label = text(amount_label, cx);
        self.amount
            .update(cx, |field, cx| field.set_label(amount_label, cx));

        let width = self.width.get();
        let wide = width >= WIDE;
        let preview_width = if wide { width - WIDE_FORM - 1.0 } else { width };
        let preview = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(shift_preview(
                ShiftTool::Shift,
                &self.preview,
                by_frames,
                preview_width,
                &self.preview_scroll,
                window,
                cx,
            ))
            .child(self.footer(cx));
        let form = self.form(window, cx);
        let dir = program_direction(cx);
        let body = div().size_full().flex().text_align_for(dir);
        let has_rows = self
            .preview
            .as_ref()
            .is_ok_and(|preview| !preview.rows.is_empty());
        let body = if wide {
            body.flex_row_for(dir)
                .child(form.w(px(WIDE_FORM)).h_full().flex_shrink_0())
                .child(div().w(px(1.0)).h_full().flex_shrink_0().bg(rgba(c.line)))
                .child(
                    preview
                        .h_full()
                        .when(!has_rows, |preview| preview.justify_center()),
                )
        } else if !has_rows {
            let (above, between, below) =
                free_space_as_qt_grid_shares_it(f32::from(self.form_scroll.bounds().size.height));
            body.flex_col()
                .child(free_space(above))
                .child(form.w_full().min_h(px(LEAST_FORM)))
                .child(free_space(between))
                .child(preview.flex_none().w_full())
                .child(free_space(below))
        } else {
            body.flex_col()
                .child(form.w_full().min_h(px(LEAST_FORM)))
                .child(preview.w_full().min_h(px(LEAST_PREVIEW)))
        };
        div()
            .id("shift-times")
            .key_context("ShiftTimes")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .text_color(rgba(c.text))
            .child(measure_width(&self.width, cx))
            .child(body)
    }
}

fn free_space_as_qt_grid_shares_it(form: f32) -> (f32, f32, f32) {
    let form = form.max(LEAST_FORM);
    let above = form / (form + PREVIEW_WITHOUT_ROWS) / 2.0;
    (above, 0.5, 0.5 - above)
}

fn free_space(share: f32) -> gpui::Div {
    div()
        .flex_none()
        .flex_basis(px(0.0))
        .flex_grow(share)
        .min_h(px((LEAST_PREVIEW - PREVIEW_WITHOUT_ROWS) * share))
}

pub struct ShiftTimesPanelRegistration;

impl PanelRegistration for ShiftTimesPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("shift-times".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(160.0)),
            toggle_command: Some(SHOW_SHIFT_TIMES_COMMAND_ID.into()),
            ..PanelDescriptor::new(SHIFT_TIMES_PANEL_NAME, "time-shift-shift-times")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let id = settings_window(window, cx);
        let state =
            shift_times_state(id, cx).expect("the settings are installed before the panels");
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity = cx.new(|cx| ShiftTimesPanel::new(id, state, i18n.clone(), window, cx));
        DockPanelEntry::new(meta, entity)
    }
}
