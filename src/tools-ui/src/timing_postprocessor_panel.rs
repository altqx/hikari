use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    Global, IntoElement, KeyDownEvent, Render, ScrollHandle, SharedString, Subscription, Task,
    WeakEntity, Window, div, prelude::*, px, size,
};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, LinkButton, ScrollBar, SpinBox, SpinBoxEvent, ToolButton,
    number_format, rgba,
};
use hikari_shell::{
    I18nEntity, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, MediaSessionChanged,
    MediaSessionHandle, PanelDescriptor, PanelRegistration, UiFont, WorkspaceHandle,
    active_settings_window, program_direction, shell_window_of,
};
use hikari_tools::shift_times::{ShiftOutcome, ShiftTimesSettings, shift_rule};
use hikari_tools::{ShiftPreview, ShiftPreviewRow, ShiftTool};
use serde_json::json;

use crate::shift_parts::{
    ShiftLines, ShiftPresetBar, beside_scrolled, count_text, measure_width, rule_line, shift_need,
    shift_preview, text, text_with,
};
use crate::shift_times_panel::{SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, focus_grid};
use crate::shift_times_state::{
    ShiftTimesStateEntity, has_exact_timebase, has_keyframes, preview_shift, run_shift,
    shift_times_state,
};
use crate::timing_assistant::{TimingAssistantEvent, TimingAssistantView, text_width, time_text};

pub const TIMING_POSTPROCESSOR_PANEL_NAME: &str = "Postprocessor";

const REFRESH_DELAY: Duration = Duration::from_millis(120);
const FIRST_CHANGES: usize = 3;
const MAX_MS: i64 = 100_000;
const MS_STEP: i64 = 10;
const MS_WIDTH: f32 = 110.0;
const MARGIN: f32 = 12.0;
const RULE_INDENT: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    LeadIn = 1,
    LeadOut = 2,
    CloseGaps = 4,
    SnapToKeyframes = 8,
}

/// One millisecond box of a rule: its label and the setting it edits.
struct MsField {
    rule: Rule,
    label: &'static str,
    get: fn(&ShiftTimesSettings) -> i32,
    set: fn(&mut ShiftTimesSettings, i32),
}

macro_rules! ms_field {
    ($rule:expr, $label:literal, $field:ident) => {
        MsField {
            rule: $rule,
            label: $label,
            get: |settings| settings.$field,
            set: |settings, ms| settings.$field = ms,
        }
    };
}

const MS_FIELDS: [MsField; 9] = [
    ms_field!(Rule::LeadIn, "time-shift-start-earlier-by", lead_in),
    ms_field!(Rule::LeadOut, "time-shift-end-later-by", lead_out),
    ms_field!(
        Rule::CloseGaps,
        "time-shift-start-back-to-the-previous",
        threshold_start
    ),
    ms_field!(
        Rule::CloseGaps,
        "time-shift-end-on-to-the-next",
        threshold_end
    ),
    ms_field!(
        Rule::CloseGaps,
        "time-shift-join-lines-that-overlap-by",
        max_overlap
    ),
    ms_field!(
        Rule::SnapToKeyframes,
        "time-shift-start-within-before",
        keyframe_before_start
    ),
    ms_field!(
        Rule::SnapToKeyframes,
        "time-shift-start-within-after",
        keyframe_after_start
    ),
    ms_field!(
        Rule::SnapToKeyframes,
        "time-shift-end-within-before",
        keyframe_before_end
    ),
    ms_field!(
        Rule::SnapToKeyframes,
        "time-shift-end-within-after",
        keyframe_after_end
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Rules,
    Changes,
    Assistant,
}

/// qt-final's `TimingPostprocessorPanel`: the rules, what they would change, and the Timing
/// assistant.
pub struct TimingPostprocessorPanel {
    window: WindowId,
    focus: FocusHandle,
    i18n: Entity<I18nEntity>,
    state: Entity<ShiftTimesStateEntity>,
    presets: Entity<ShiftPresetBar>,
    lines: Entity<ShiftLines>,
    boxes: Vec<Entity<SpinBox>>,
    assistant: Entity<TimingAssistantView>,
    page: Page,
    preview: Result<ShiftPreview, SharedString>,
    message: Option<SharedString>,
    exact: bool,
    keyframes: bool,
    stale: bool,
    refreshing: Option<Task<()>>,
    form_scroll: ScrollHandle,
    changes_scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    session: Option<Subscription>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct PostprocessorPanels(HashMap<WindowId, WeakEntity<TimingPostprocessorPanel>>);

impl Global for PostprocessorPanels {}

fn panel_of(window: WindowId, cx: &App) -> Option<Entity<TimingPostprocessorPanel>> {
    cx.try_global::<PostprocessorPanels>()?
        .0
        .get(&window)?
        .upgrade()
}

/// Runs the active window's postprocessor on the active document; its panel shows a failure.
pub fn run_timing_postprocessor(cx: &mut App) -> Result<ShiftOutcome, SharedString> {
    let window = active_settings_window(cx);
    match panel_of(window, cx) {
        Some(panel) => panel.update(cx, |panel, cx| panel.apply(cx)),
        None => run_shift(ShiftTool::Postprocessor, window, cx),
    }
}

/// Turns the window's Timing postprocessor panel to its Timing assistant page and focuses it.
/// `false` when the window has not built the panel.
pub fn open_timing_assistant(window: &mut Window, cx: &mut App) -> bool {
    let Some(panel) = panel_of(settings_window(window, cx), cx) else {
        return false;
    };
    panel.update(cx, |panel, cx| panel.open_assistant(window, cx));
    true
}

pub(crate) fn settings_window(window: &Window, cx: &App) -> WindowId {
    shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0))
}

impl TimingPostprocessorPanel {
    pub fn new(
        window_id: WindowId,
        state: Entity<ShiftTimesStateEntity>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const TOOL: ShiftTool = ShiftTool::Postprocessor;
        let presets =
            cx.new(|cx| ShiftPresetBar::new(TOOL, i18n.clone(), state.clone(), window, cx));
        let (read, write) = (state.clone(), state.clone());
        let lines = cx.new(|cx| {
            ShiftLines::new(
                i18n.clone(),
                move |cx| {
                    let state = read.read(cx).state();
                    (state.pp_which_lines(), state.pp_styles().to_owned())
                },
                move |which, styles, cx| {
                    write.update(cx, |state, cx| {
                        state.change(cx, |state| {
                            state.update_settings(|_, pp_lines, pp_styles| {
                                *pp_lines = which;
                                *pp_styles = styles;
                            });
                        });
                    });
                },
                window,
                cx,
            )
        });
        let assistant = cx.new(|cx| TimingAssistantView::new(i18n.clone(), cx));
        let mut subs = vec![
            cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                for spin in &this.boxes {
                    let unit = number_format(this.i18n.read(cx).runtime(), "time-shift-ms");
                    spin.update(cx, |spin, cx| spin.set_format(unit, window, cx));
                }
                this.schedule(cx);
            }),
            cx.subscribe_in(
                &assistant,
                window,
                |this, _, event, window, cx| match event {
                    TimingAssistantEvent::Back => this.back_to_rules(window, cx),
                },
            ),
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.show_settings(window, cx);
                this.lines.update(cx, |_, cx| cx.notify());
                this.schedule(cx);
            }),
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
                    if event.timeline_changed {
                        this.schedule(cx);
                    }
                }),
            );
        }
        let mut boxes = Vec::with_capacity(MS_FIELDS.len());
        for field in &MS_FIELDS {
            let ms = (field.get)(state.read(cx).state().settings());
            let unit = number_format(i18n.read(cx).runtime(), "time-shift-ms");
            let spin = cx.new(|cx| {
                let mut spin = SpinBox::new(i64::from(ms), 0, MAX_MS, window, cx);
                spin.set_step(MS_STEP);
                spin.set_format(unit, window, cx);
                spin
            });
            subs.push(
                cx.subscribe(&spin, |this, _, SpinBoxEvent::Changed(ms), cx| {
                    let ms = *ms as i32;
                    if (field.get)(this.state.read(cx).state().settings()) != ms {
                        this.edit(cx, |settings| (field.set)(settings, ms));
                    }
                }),
            );
            boxes.push(spin);
        }
        let panel = cx.entity().downgrade();
        cx.default_global::<PostprocessorPanels>()
            .0
            .insert(window_id, panel);
        let mut this = Self {
            window: window_id,
            focus: cx.focus_handle(),
            i18n,
            state,
            presets,
            lines,
            boxes,
            assistant,
            page: Page::Rules,
            preview: Ok(ShiftPreview::default()),
            message: None,
            exact: false,
            keyframes: false,
            stale: true,
            refreshing: None,
            form_scroll: ScrollHandle::new(),
            changes_scroll: ScrollHandle::new(),
            width: Rc::default(),
            session: None,
            _subs: subs,
        };
        this.watch_session(cx);
        this.show_settings(window, cx);
        this
    }

    fn settings<'a>(&self, cx: &'a App) -> &'a ShiftTimesSettings {
        self.state.read(cx).state().settings()
    }

    fn rule_on(&self, rule: Rule, cx: &App) -> bool {
        self.settings(cx).postprocessor & rule as i32 != 0
    }

    fn edit(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut ShiftTimesSettings)) {
        self.state.update(cx, |state, cx| {
            state.change(cx, |state| {
                state.update_settings(|settings, _, _| edit(settings));
            });
        });
    }

    fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, spin) in MS_FIELDS.iter().zip(&self.boxes) {
            let ms = i64::from((field.get)(self.settings(cx)));
            let off = !self.rule_on(field.rule, cx);
            spin.update(cx, |spin, cx| {
                spin.set_disabled(off, cx);
                if spin.value() != ms {
                    spin.set_value(ms, window, cx);
                }
            });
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
        self.keyframes = has_keyframes(cx);
        self.preview = preview_shift(ShiftTool::Postprocessor, self.window, cx);
        cx.notify();
    }

    fn changed(&self) -> usize {
        self.preview.as_ref().map_or(0, |preview| preview.changed)
    }

    fn apply(&mut self, cx: &mut Context<Self>) -> Result<ShiftOutcome, SharedString> {
        let outcome = run_shift(ShiftTool::Postprocessor, self.window, cx);
        self.message = outcome.as_ref().err().cloned();
        self.refresh(cx);
        outcome
    }

    pub fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Assistant;
        self.assistant
            .update(cx, |assistant, cx| assistant.restart(Some(window), cx));
        cx.notify();
    }

    pub fn is_assistant_open(&self) -> bool {
        self.page == Page::Assistant
    }

    pub fn assistant(&self) -> &Entity<TimingAssistantView> {
        &self.assistant
    }

    fn back_to_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Rules;
        window.focus(&self.focus, cx);
        self.assistant
            .update(cx, |assistant, cx| assistant.set_active(false, cx));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let held = &keys.modifiers;
        match keys.key.as_str() {
            "enter" if held.control && !held.shift && !held.alt => {
                self.refresh(cx);
                if self.changed() > 0 {
                    let _ = self.apply(cx);
                }
            }
            "escape" if !held.modified() => match self.page {
                Page::Rules => focus_grid(window, cx),
                Page::Changes | Page::Assistant => self.back_to_rules(window, cx),
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    fn page_header(&self, title: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let dir = program_direction(cx);
        let (left, right) = if dir.is_rtl() {
            (MARGIN, 8.0)
        } else {
            (8.0, MARGIN)
        };
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .pt(px(8.0))
            .pl(px(left))
            .pr(px(right))
            .child(
                ToolButton::new(
                    "postprocessor-back",
                    "chevron-left",
                    text("time-shift-back", cx),
                )
                .on_click(cx.listener(|this, _, window, cx| this.back_to_rules(window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(title, cx)),
            )
    }

    fn rule(
        &self,
        rule: Rule,
        title: &str,
        body: gpui::Div,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let bit = rule as i32;
        let dir = program_direction(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                indented(div(), -6.0, dir).flex().flex_row_for(dir).child(
                    CheckBox::new(("postprocessor-rule", bit as usize), text(title, cx))
                        .checked(self.rule_on(rule, cx))
                        .on_toggle(move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.edit(cx, |settings| {
                                    if on {
                                        settings.postprocessor |= bit;
                                    } else {
                                        settings.postprocessor &= !bit;
                                    }
                                });
                            });
                        }),
                ),
            )
            .child(
                indented(div(), RULE_INDENT, dir)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(body),
            )
    }

    fn sentence(&self, rule: Rule, key: &str, window: &Window, cx: &App) -> gpui::Div {
        let c = ControlColours::active(cx);
        let ink = if self.rule_on(rule, cx) {
            c.text
        } else {
            c.disabled
        };
        let label = text(key, cx);
        let widest_word = label
            .split_whitespace()
            .map(|word| text_width(window, word, false, cx))
            .fold(px(0.0), gpui::Pixels::max);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row_for(program_direction(cx))
            .text_color(rgba(ink))
            .child(div().flex_1().min_w(widest_word.ceil()).child(label))
    }

    fn ms_box(&self, index: usize) -> gpui::Div {
        div()
            .w(px(MS_WIDTH))
            .flex_shrink_0()
            .child(self.boxes[index].clone())
    }

    fn ms_rows(&self, rule: Rule, window: &Window, cx: &App) -> gpui::Div {
        let rows = MS_FIELDS
            .iter()
            .enumerate()
            .filter(|(_, field)| field.rule == rule);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(rows.map(|(index, field)| {
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(self.sentence(rule, field.label, window, cx))
                    .child(self.ms_box(index))
            }))
    }

    fn gaps_body(&self, window: &Window, cx: &App) -> gpui::Div {
        let c = ControlColours::active(cx);
        let settings = self.settings(cx);
        let nothing_to_close = self.rule_on(Rule::CloseGaps, cx)
            && settings.threshold_start == 0
            && settings.threshold_end == 0
            && settings.max_overlap == 0;
        self.ms_rows(Rule::CloseGaps, window, cx)
            .children(nothing_to_close.then(|| {
                div()
                    .text_color(rgba(c.warning))
                    .child(text("time-shift-both-gap-limits-are-0", cx))
            }))
    }

    fn snap_body(&self, window: &Window, cx: &App) -> gpui::Div {
        const FIRST_BOX: usize = 5;
        let c = ControlColours::active(cx);
        let heading = |key: &str| {
            div()
                .w(px(MS_WIDTH))
                .flex_shrink_0()
                .text_color(rgba(c.muted))
                .child(text(key, cx))
        };
        let row = |label: &str, before: usize| {
            div()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(8.0))
                .child(self.sentence(Rule::SnapToKeyframes, label, window, cx))
                .child(self.ms_box(before))
                .child(self.ms_box(before + 1))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .gap(px(8.0))
                    .child(div().flex_1())
                    .child(heading("time-shift-before"))
                    .child(heading("time-shift-after")),
            )
            .child(row("time-shift-start-within", FIRST_BOX))
            .child(row("time-shift-end-within", FIRST_BOX + 2))
    }

    fn change_count(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let (status, ink) = match &self.preview {
            Err(problem) => (problem.clone(), c.danger),
            Ok(preview) if preview.changed == 0 => (text("time-shift-no-line-changes", cx), c.text),
            Ok(preview) => (
                count_text("time-shift-line-s-change", preview.changed, cx),
                c.text,
            ),
        };
        let show = (self.changed() > 0).then(|| {
            LinkButton::new(
                "postprocessor-show-changes",
                text("time-shift-show-changes", cx),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.page = Page::Changes;
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgba(ink))
                    .child(status),
            )
            .children(show)
    }

    fn first_changes(&self, cx: &App) -> Vec<impl IntoElement + use<>> {
        let rows = self.preview.iter().flat_map(|preview| &preview.rows);
        rows.filter(|row| row.line.changed())
            .take(FIRST_CHANGES)
            .map(|row| {
                div()
                    .text_left()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(UiFont::mono_family(cx))
                    .child(first_change_text(row, &text("time-shift-kf", cx)))
            })
            .collect()
    }

    fn form(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let need_video = (!self.exact).then(|| {
            shift_need(
                "postprocessor-open-video",
                "time-shift-the-rules-need-a-video",
                "time-shift-open-video",
                "open-video",
                "GLOBAL_OPEN_VIDEO",
                cx,
            )
        });
        let snap_on = self.rule_on(Rule::SnapToKeyframes, cx);
        let need_keyframes = (snap_on && self.exact && !self.keyframes).then(|| {
            indented(div(), RULE_INDENT, dir).child(shift_need(
                "postprocessor-open-keyframes",
                "time-shift-needs-keyframes",
                "time-shift-open-keyframes",
                "open-keyframes",
                "GLOBAL_OPEN_KEYFRAMES",
                cx,
            ))
        });
        let lines = div()
            .flex()
            .flex_row_for(dir)
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .pt(px(4.0))
                    .text_color(rgba(c.muted))
                    .child(text("time-shift-lines", cx)),
            )
            .child(div().flex_1().min_w_0().child(self.lines.clone()));
        let lead_in = self.ms_rows(Rule::LeadIn, window, cx);
        let lead_out = self.ms_rows(Rule::LeadOut, window, cx);
        let gaps = self.gaps_body(window, cx);
        let snap = self.snap_body(window, cx);
        let content = div()
            .p(px(MARGIN))
            .flex()
            .flex_col()
            .gap(px(MARGIN))
            .child(self.presets.clone())
            .children(need_video)
            .child(lines)
            .child(self.rule(Rule::LeadIn, "time-shift-lead-in-9ffdea16", lead_in, cx))
            .child(self.rule(Rule::LeadOut, "time-shift-lead-out-ae7063f9", lead_out, cx))
            .child(self.rule(Rule::CloseGaps, "time-shift-close-small-gaps", gaps, cx))
            .child(self.rule(
                Rule::SnapToKeyframes,
                "time-shift-snap-to-keyframes",
                snap,
                cx,
            ))
            .children(need_keyframes)
            .child(rule_line(cx))
            .child(self.change_count(cx))
            .children(self.first_changes(cx));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .id("postprocessor-form")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.form_scroll)
                    .child(content),
            )
            .child(beside_scrolled(
                ScrollBar::vertical("postprocessor-form-bar", &self.form_scroll),
                dir,
            ))
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let step = text("time-shift-timing-postprocessor", cx).to_string();
        let message = self.message.clone().map(|message| {
            div()
                .mx(px(MARGIN))
                .mt(px(8.0))
                .text_color(rgba(c.danger))
                .child(message)
        });
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(rule_line(cx))
            .children(message)
            .child(
                div()
                    .m(px(MARGIN))
                    .flex()
                    .flex_row_for(program_direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgba(c.muted))
                            .child(text_with("time-shift-one-undo-step", step, cx)),
                    )
                    .child(
                        Button::new("postprocessor-apply", text("time-shift-apply", cx))
                            .primary()
                            .disabled(self.changed() == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = this.apply(cx);
                            })),
                    ),
            )
    }
}

fn indented(block: gpui::Div, by: f32, dir: LayoutDirection) -> gpui::Div {
    if dir.is_rtl() {
        block.mr(px(by))
    } else {
        block.ml(px(by))
    }
}

/// `12  0:00:01.00 → 0:00:00.90`, with the word for a keyframe when the time snapped to one.
fn first_change_text(row: &ShiftPreviewRow, keyframe: &str) -> String {
    let line = &row.line;
    let (before, after, snapped) = if line.start != line.start_before {
        (line.start_before, line.start, shift_rule::SNAPPED_START)
    } else {
        (line.end_before, line.end, shift_rule::SNAPPED_END)
    };
    let after = if line.rules & snapped != 0 {
        keyframe.to_owned()
    } else {
        time_text(after)
    };
    format!("{}  {} → {after}", line.row + 1, time_text(before))
}

impl EventEmitter<PanelEvent> for TimingPostprocessorPanel {}

impl Focusable for TimingPostprocessorPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.page {
            Page::Assistant => self.assistant.focus_handle(cx),
            _ => self.focus.clone(),
        }
    }
}

impl BasePanel for TimingPostprocessorPanel {
    fn panel_name(&self) -> &'static str {
        TIMING_POSTPROCESSOR_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(TIMING_POSTPROCESSOR_PANEL_NAME);
        state.info = PanelInfo::panel(json!({ "assistant": self.is_assistant_open() }));
        state
    }
}

impl Panel for TimingPostprocessorPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(
            self.i18n
                .read(cx)
                .get("time-shift-timing-postprocessor")
                .into_owned(),
        )
    }
}

impl Render for TimingPostprocessorPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_when_shown(cx);
        let c = ControlColours::active(cx);
        let page = match self.page {
            Page::Rules => self.form(window, cx).into_any_element(),
            Page::Changes => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.page_header("time-shift-changes", cx))
                .child(shift_preview(
                    ShiftTool::Postprocessor,
                    &self.preview,
                    false,
                    self.width.get(),
                    &self.changes_scroll,
                    window,
                    cx,
                ))
                .into_any_element(),
            Page::Assistant => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.page_header("time-shift-timing-assistant", cx))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .m(px(MARGIN))
                        .child(self.assistant.clone()),
                )
                .into_any_element(),
        };
        div()
            .id("timing-postprocessor")
            .key_context("TimingPostprocessor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .text_align_for(program_direction(cx))
            .text_color(rgba(c.text))
            .relative()
            .child(measure_width(&self.width, cx))
            .child(page)
            .child(self.footer(cx))
    }
}

pub struct TimingPostprocessorPanelRegistration;

impl PanelRegistration for TimingPostprocessorPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("timing-postprocessor".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(160.0)),
            toggle_command: Some(SHOW_TIMING_POSTPROCESSOR_COMMAND_ID.into()),
            ..PanelDescriptor::new(
                TIMING_POSTPROCESSOR_PANEL_NAME,
                "time-shift-timing-postprocessor",
            )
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
        let entity =
            cx.new(|cx| TimingPostprocessorPanel::new(id, state, i18n.clone(), window, cx));
        DockPanelEntry::new(meta, entity)
    }
}
