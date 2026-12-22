use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, KeyboardButton, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use hikari_document::{DocumentSession, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandRegistry, DocumentSessionEntity, I18nEntity, LocaleChanged,
    MediaSessionChanged, MediaSessionHandle, SettingsChanged, SettingsHandle, ToastHandle,
    ToastLevel, WorkspaceHandle, active_theme, colour_to_rgba,
    controls::{Button, ButtonKind},
};
use hikari_subtitle::SharedLine;
use hikari_theme::{ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::shift_times::ShiftTimesSettings;
use hikari_tools::timebase::LegacyTimebase;
use hikari_tools::{
    TimingEdge, TimingReason, TimingSuggestion, TimingToward, accept_timing, change_lead,
    extend_neighbour, nudge_edge_by_frames, nudge_edge_by_ms, snap_to_adjacent_keyframe,
    snap_to_scene, suggest_timing,
};
use serde_json::json;

use crate::shift_times_panel::{build_shift_timebase, has_shift_timebase};

pub const TIMING_ASSISTANT_COMMAND_ID: &str = "GLOBAL_TIMING_ASSISTANT";
pub const TIMING_ASSISTANT_ACCEPT_COMMAND_ID: &str = "GLOBAL_TIMING_ASSISTANT_ACCEPT";

const STRIP_MARGIN_MS: i32 = 1500;
const RULE_BITS: i64 = 15;
const LEGACY_PANEL_BIT: i32 = 16;
const NUDGE_STEP_MS: i32 = 10;
const NARROW_WIDTH_PX: f32 = 560.0;
const CHANGE_FIELD_WIDTH_PX: f32 = 110.0;

pub(crate) fn text_width(window: &Window, text: &str, mono: bool, cx: &App) -> gpui::Pixels {
    let style = window.text_style();
    let mut run = style.to_run(text.len());
    if mono {
        run.font.family = UiFont::mono_family(cx);
    }
    let size = style.font_size.to_pixels(window.rem_size());
    window
        .text_system()
        .shape_line(text.to_owned().into(), size, &[run], None)
        .width()
        .ceil()
}

/// Postprocessor rules and line filter the assistant applies, read from `postprocessor.*` settings.
pub fn postprocessor_run_settings(cx: &App) -> ShiftTimesSettings {
    let mut s = ShiftTimesSettings::default();
    let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        s.postprocessor = LEGACY_PANEL_BIT;
        return s;
    };
    let store = store.read(cx);
    let int = |id: &str| store.integer(id, WindowId(0)) as i32;
    s.postprocessor =
        ((store.integer("postprocessor.on", WindowId(0)) & RULE_BITS) as i32) | LEGACY_PANEL_BIT;
    s.lead_in = int("postprocessor.leadIn");
    s.lead_out = int("postprocessor.leadOut");
    s.threshold_start = int("postprocessor.thresholdStart");
    s.threshold_end = int("postprocessor.thresholdEnd");
    s.max_overlap = int("postprocessor.maxOverlap");
    s.keyframe_before_start = int("postprocessor.keyframeBeforeStart");
    s.keyframe_after_start = int("postprocessor.keyframeAfterStart");
    s.keyframe_before_end = int("postprocessor.keyframeBeforeEnd");
    s.keyframe_after_end = int("postprocessor.keyframeAfterEnd");
    s.which_lines = int("postprocessor.whichLines");
    s.styles = store.text("postprocessor.styles", WindowId(0)).into_bytes();
    s.time_per_character = int("convert.timePerCharacter");
    s
}

fn style_chosen(settings: &ShiftTimesSettings, line: &SharedLine) -> bool {
    if settings.which_lines != 5 {
        return true;
    }
    String::from_utf8_lossy(&settings.styles)
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|s| s.as_bytes() == line.style.as_slice())
}

fn is_assistant_setting(id: &str) -> bool {
    id.starts_with("postprocessor.") || id == "convert.timePerCharacter"
}

/// Video timing the assistant and timing helpers need: an exact timebase, keyframes, and the shown frame.
pub struct VideoTiming {
    pub timebase: LegacyTimebase,
    pub keyframes: Vec<i32>,
    pub frame: i32,
}

pub fn video_timing(cx: &App) -> Option<VideoTiming> {
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    let timebase = build_shift_timebase(Some(media))?;
    Some(VideoTiming {
        timebase,
        keyframes: media.timeline().keyframes().to_vec(),
        frame: media.current_frame().unwrap_or(0) as i32,
    })
}

fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantSnapshot {
    NoLine,
    Skipped { count: usize },
    Ready(Box<AssistantLine>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantLine {
    pub index: usize,
    pub count: usize,
    pub style: String,
    pub text: String,
    pub suggestion: TimingSuggestion,
    pub lead_in: i32,
    pub lead_out: i32,
    pub keyframes_ms: Vec<i32>,
    pub window_start: i32,
    pub window_end: i32,
}

pub fn assistant_snapshot(
    session: &DocumentSession,
    timing: &VideoTiming,
    settings: &ShiftTimesSettings,
) -> AssistantSnapshot {
    let Some(active) = session.selection().active else {
        return AssistantSnapshot::NoLine;
    };
    let mut index = 0;
    let mut count = 0;
    let mut chosen: Option<&SharedLine> = None;
    for l in session.document().lines() {
        if l.comment || !style_chosen(settings, l) {
            continue;
        }
        count += 1;
        if l.id == active {
            index = count;
            chosen = Some(l);
        }
    }
    let Some(line) = chosen else {
        return AssistantSnapshot::Skipped { count };
    };
    let Some(s) = suggest_timing(
        session.document(),
        active,
        &timing.timebase,
        &timing.keyframes,
        settings,
    ) else {
        return AssistantSnapshot::NoLine;
    };
    let keyframes_ms = timing
        .keyframes
        .iter()
        .map(|&kf| (timing.timebase.start_time_for(kf) / 10) * 10)
        .filter(|&t| t >= s.start_before - STRIP_MARGIN_MS && t <= s.end_before + STRIP_MARGIN_MS)
        .collect();
    AssistantSnapshot::Ready(Box::new(AssistantLine {
        index,
        count,
        style: String::from_utf8_lossy(&line.style).into_owned(),
        text: String::from_utf8_lossy(&line.text).into_owned(),
        suggestion: s,
        lead_in: settings.lead_in,
        lead_out: settings.lead_out,
        keyframes_ms,
        window_start: (s.start_ms.min(s.start_before) - STRIP_MARGIN_MS).max(0),
        window_end: s.end_ms.max(s.end_before) + STRIP_MARGIN_MS,
    }))
}

fn current_snapshot(timing: Option<&VideoTiming>, cx: &App) -> AssistantSnapshot {
    let (Some(session), Some(timing)) = (active_session(cx), timing) else {
        return AssistantSnapshot::NoLine;
    };
    let settings = postprocessor_run_settings(cx);
    assistant_snapshot(session.read(cx).session(), timing, &settings)
}

fn next_line_after_active(
    session: &DocumentSession,
    settings: &ShiftTimesSettings,
) -> Option<Selection> {
    let active = session.selection().active?;
    let mut seen = false;
    for l in session.document().lines() {
        if seen && !l.comment && style_chosen(settings, l) {
            return Some(Selection::single(l.id));
        }
        seen |= l.id == active;
    }
    None
}

pub fn skip_timing_suggestion(cx: &mut App) -> bool {
    let Some(entity) = active_session(cx) else {
        return false;
    };
    let settings = postprocessor_run_settings(cx);
    let Some(next) = next_line_after_active(entity.read(cx).session(), &settings) else {
        return false;
    };
    entity.update(cx, |doc, cx| doc.set_selection(next, cx))
}

/// Applies the suggestion for the active line (with optional overridden times) and steps to the next line.
pub fn accept_timing_suggestion(start_ms: Option<i32>, end_ms: Option<i32>, cx: &mut App) -> bool {
    let (Some(entity), Some(timing)) = (active_session(cx), video_timing(cx)) else {
        return false;
    };
    let settings = postprocessor_run_settings(cx);
    let accepted = entity.update(cx, |doc, cx| {
        doc.update_session(cx, |session| {
            let Some(active) = session.selection().active else {
                return false;
            };
            let Some(mut s) = suggest_timing(
                session.document(),
                active,
                &timing.timebase,
                &timing.keyframes,
                &settings,
            ) else {
                return false;
            };
            if let Some(start) = start_ms {
                s.start_ms = start;
            }
            if let Some(end) = end_ms {
                s.end_ms = end;
            }
            accept_timing(session, &s).is_ok()
        })
    });
    if accepted {
        skip_timing_suggestion(cx);
    }
    accepted
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimingHelper {
    SnapToScene,
    SnapToKeyframe(TimingEdge, TimingToward),
    Lead(TimingEdge, bool),
    Nudge(TimingEdge, i32, bool),
    Extend(TimingToward),
}

pub const TIMING_HELPER_COMMANDS: [(&str, TimingHelper); 15] = [
    ("GLOBAL_SNAP_TO_SCENE", TimingHelper::SnapToScene),
    (
        "GLOBAL_SNAP_START_TO_PREVIOUS_KEYFRAME",
        TimingHelper::SnapToKeyframe(TimingEdge::Start, TimingToward::Previous),
    ),
    (
        "GLOBAL_SNAP_START_TO_NEXT_KEYFRAME",
        TimingHelper::SnapToKeyframe(TimingEdge::Start, TimingToward::Next),
    ),
    (
        "GLOBAL_SNAP_END_TO_PREVIOUS_KEYFRAME",
        TimingHelper::SnapToKeyframe(TimingEdge::End, TimingToward::Previous),
    ),
    (
        "GLOBAL_SNAP_END_TO_NEXT_KEYFRAME",
        TimingHelper::SnapToKeyframe(TimingEdge::End, TimingToward::Next),
    ),
    (
        "GLOBAL_ADD_LEAD_IN",
        TimingHelper::Lead(TimingEdge::Start, true),
    ),
    (
        "GLOBAL_REMOVE_LEAD_IN",
        TimingHelper::Lead(TimingEdge::Start, false),
    ),
    (
        "GLOBAL_ADD_LEAD_OUT",
        TimingHelper::Lead(TimingEdge::End, true),
    ),
    (
        "GLOBAL_REMOVE_LEAD_OUT",
        TimingHelper::Lead(TimingEdge::End, false),
    ),
    (
        "GLOBAL_START_FRAME_EARLIER",
        TimingHelper::Nudge(TimingEdge::Start, -1, false),
    ),
    (
        "GLOBAL_START_FRAME_LATER",
        TimingHelper::Nudge(TimingEdge::Start, 1, false),
    ),
    (
        "GLOBAL_END_FRAME_EARLIER",
        TimingHelper::Nudge(TimingEdge::End, -1, false),
    ),
    (
        "GLOBAL_END_FRAME_LATER",
        TimingHelper::Nudge(TimingEdge::End, 1, false),
    ),
    (
        "GLOBAL_END_LATER_SHIFT_FOLLOWING",
        TimingHelper::Nudge(TimingEdge::End, 1, true),
    ),
    (
        "GLOBAL_END_EARLIER_SHIFT_FOLLOWING",
        TimingHelper::Nudge(TimingEdge::End, -1, true),
    ),
];

pub const EXTEND_COMMANDS: [(&str, TimingHelper); 2] = [
    (
        "GLOBAL_EXTEND_PREVIOUS_TO_START",
        TimingHelper::Extend(TimingToward::Previous),
    ),
    (
        "GLOBAL_EXTEND_NEXT_TO_END",
        TimingHelper::Extend(TimingToward::Next),
    ),
];

/// Runs one Timing-menu helper on the active document; `false` means no line changed.
pub fn run_timing_helper(helper: TimingHelper, cx: &mut App) -> bool {
    let Some(entity) = active_session(cx) else {
        return false;
    };
    let timing = video_timing(cx);
    let lead_ms = |edge: TimingEdge, cx: &App| {
        cx.try_global::<SettingsHandle>().map_or(0, |h| {
            let id = match edge {
                TimingEdge::Start => "audio.leadInValue",
                TimingEdge::End => "audio.leadOutValue",
            };
            h.0.read(cx).integer(id, WindowId(0)) as i32
        })
    };
    let amount = match helper {
        TimingHelper::Lead(edge, _) => lead_ms(edge, cx),
        _ => 0,
    };
    entity.update(cx, |doc, cx| {
        doc.update_session(cx, |session| {
            let done = match (helper, timing.as_ref()) {
                (TimingHelper::SnapToScene, Some(t)) => {
                    snap_to_scene(session, &t.timebase, &t.keyframes, t.frame)
                }
                (TimingHelper::SnapToKeyframe(edge, toward), Some(t)) => {
                    snap_to_adjacent_keyframe(session, &t.timebase, &t.keyframes, edge, toward)
                }
                (TimingHelper::Lead(edge, add), Some(t)) => {
                    change_lead(session, &t.timebase, edge, add, amount)
                }
                (TimingHelper::Nudge(edge, steps, follow), Some(t)) => {
                    nudge_edge_by_frames(session, &t.timebase, edge, steps, follow)
                }
                (TimingHelper::Nudge(edge, steps, follow), None) => {
                    nudge_edge_by_ms(session, edge, steps * NUDGE_STEP_MS, follow)
                }
                (TimingHelper::Extend(toward), _) => extend_neighbour(session, toward),
                _ => return false,
            };
            done.is_ok()
        })
    })
}

fn report_helper(changed: bool, cx: &mut App) -> serde_json::Value {
    if !changed && let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        let text =
            crate::with_app_i18n(cx, |rt| rt.get("main-window-no-line-changed").into_owned());
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Info, text, None, cx);
        });
    }
    json!({ "changed": changed })
}

fn has_editing_target(cx: &App) -> bool {
    active_session(cx).is_some()
}

fn needs_video_and_target(cx: &App) -> CommandAvailability {
    let has_video = cx
        .try_global::<MediaSessionHandle>()
        .is_some_and(|media| has_shift_timebase(media.0.read(cx)));
    if has_video && has_editing_target(cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

fn needs_target(cx: &App) -> CommandAvailability {
    if has_editing_target(cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some("no-open-document"))
    }
}

/// Registers the Timing-menu helper commands and `GLOBAL_TIMING_ASSISTANT_ACCEPT`.
///
/// `GLOBAL_TIMING_ASSISTANT` itself needs the dock to show its panel, so the app registers it.
pub fn register_timing_helper_commands(reg: &mut CommandRegistry) {
    for (id, helper) in TIMING_HELPER_COMMANDS {
        reg.register_handler(id, move |_args, _window, cx| {
            let changed = run_timing_helper(helper, cx);
            Ok(report_helper(changed, cx))
        });
        let video_only = !matches!(helper, TimingHelper::Nudge(..));
        if video_only {
            reg.set_availability(id, needs_video_and_target);
        } else {
            reg.set_availability(id, needs_target);
        }
    }
    for (id, helper) in EXTEND_COMMANDS {
        reg.register_handler(id, move |_args, _window, cx| {
            let changed = run_timing_helper(helper, cx);
            Ok(report_helper(changed, cx))
        });
        reg.set_availability(id, needs_target);
    }
    reg.register_handler(TIMING_ASSISTANT_ACCEPT_COMMAND_ID, |_args, _window, cx| {
        let changed = accept_timing_suggestion(None, None, cx);
        Ok(report_helper(changed, cx))
    });
    reg.set_availability(TIMING_ASSISTANT_ACCEPT_COMMAND_ID, needs_video_and_target);
    reg.set_availability(TIMING_ASSISTANT_COMMAND_ID, needs_video_and_target);
}

pub fn time_text(ms: i32) -> String {
    let ms = ms.max(0);
    let cs = (ms / 10) % 100;
    let s = (ms / 1000) % 60;
    let m = (ms / 60_000) % 60;
    let h = ms / 3_600_000;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

pub fn parse_time(text: &str) -> Option<i32> {
    let number = |digits: &str| -> Option<i32> {
        let all_digits = digits.bytes().all(|b| b.is_ascii_digit());
        all_digits.then(|| digits.parse().ok())?
    };
    let short = |digits: &str| number(digits).filter(|_| digits.len() <= 2);
    let t = text.trim();
    let (hms, cs) = match t.split_once(['.', ',']) {
        Some((hms, cs)) if cs.len() == 1 => (hms, number(cs)? * 10),
        Some((hms, cs)) => (hms, short(cs)?),
        None => (t, 0),
    };
    let mut parts = hms.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    number(h)?
        .checked_mul(3_600_000)?
        .checked_add((short(m)? * 60 + short(s)?) * 1000 + cs * 10)
}

fn reason_text(i18n: &I18n, reason: TimingReason, frames: i32, lead: i32) -> String {
    let mut args = FluentArgs::new();
    match reason {
        TimingReason::OnKeyframe => i18n.get("time-shift-already-on-a-keyframe").into_owned(),
        TimingReason::KeyframeBefore | TimingReason::KeyframeAfter => {
            args.set("count", FluentValue::from(frames));
            let key = if reason == TimingReason::KeyframeBefore {
                "time-shift-snapped-to-the-keyframe-frame-10666a16"
            } else {
                "time-shift-snapped-to-the-keyframe-frame-9faeaa2d"
            };
            i18n.format(key, &args)
        }
        TimingReason::Linked | TimingReason::LeadIn | TimingReason::LeadOut => {
            args.set("arg1", FluentValue::from(lead));
            let key = match reason {
                TimingReason::Linked => "time-shift-lead-in-of-ms-linked",
                TimingReason::LeadIn => "time-shift-lead-in-of-ms",
                _ => "time-shift-lead-out-of-ms",
            };
            i18n.format(key, &args)
        }
        TimingReason::Kept => i18n.get("time-shift-no-rule-applies").into_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditField {
    Start,
    End,
}

/// The Timing assistant page: steps through lines with a suggested start and end.
pub struct TimingAssistantView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    timing: Option<VideoTiming>,
    snapshot: AssistantSnapshot,
    changing: bool,
    editing: EditField,
    replace_on_type: bool,
    start_text: String,
    end_text: String,
    accepted: usize,
    skipped: usize,
    finished: bool,
    width: f32,
    active: bool,
    session_sub: Option<(gpui::EntityId, Subscription)>,
    _subs: Vec<Subscription>,
}

pub enum TimingAssistantEvent {
    Back,
}

impl EventEmitter<TimingAssistantEvent> for TimingAssistantView {}

impl Focusable for TimingAssistantView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TimingAssistantView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify())];
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&ws, |this, _, cx| this.refresh(cx)));
        }
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&media, |this, _, event: &MediaSessionChanged, cx| {
                    if event.timeline_changed {
                        this.timing = None;
                        this.refresh(cx);
                    }
                }),
            );
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                    let mut changed = event.changed_ids.iter();
                    if event.full_reload || changed.any(|id| is_assistant_setting(id)) {
                        this.refresh(cx);
                    }
                }),
            );
        }
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            i18n,
            timing: None,
            snapshot: AssistantSnapshot::NoLine,
            changing: false,
            editing: EditField::Start,
            replace_on_type: false,
            start_text: String::new(),
            end_text: String::new(),
            accepted: 0,
            skipped: 0,
            finished: false,
            width: 0.0,
            active: false,
            session_sub: None,
            _subs: subs,
        };
        view.refresh(cx);
        view
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.active = active;
        if !active {
            self.session_sub = None;
        }
        self.refresh(cx);
    }

    fn ready(&self) -> Option<&AssistantLine> {
        match &self.snapshot {
            AssistantSnapshot::Ready(line) if !self.finished => Some(line),
            _ => None,
        }
    }

    pub fn snapshot(&self) -> &AssistantSnapshot {
        &self.snapshot
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let session = active_session(cx);
        let watched = self.session_sub.as_ref().map(|(id, _)| *id);
        if session.as_ref().map(Entity::entity_id) != watched {
            self.session_sub = session.map(|entity| {
                let id = entity.entity_id();
                (id, cx.observe(&entity, |this, _, cx| this.refresh(cx)))
            });
        }
        if self.timing.is_none() {
            self.timing = video_timing(cx);
        }
        let next = current_snapshot(self.timing.as_ref(), cx);
        if next != self.snapshot {
            self.snapshot = next;
            cx.notify();
        }
    }

    pub fn restart(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.accepted = 0;
        self.skipped = 0;
        self.finished = false;
        self.changing = false;
        self.set_active(true, cx);
        if let Some(window) = window {
            window.focus(&self.focus_handle, cx);
        }
    }

    pub fn step(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(line) = self.ready() else {
            return;
        };
        let last = line.index >= line.count;
        if accept {
            let (start, end) = if self.changing {
                match (parse_time(&self.start_text), parse_time(&self.end_text)) {
                    (Some(s), Some(e)) => (Some(s), Some(e)),
                    _ => return,
                }
            } else {
                (None, None)
            };
            if accept_timing_suggestion(start, end, cx) {
                self.accepted += 1;
            }
        } else {
            skip_timing_suggestion(cx);
            self.skipped += 1;
        }
        self.changing = false;
        self.finished = last;
        self.snapshot = current_snapshot(self.timing.as_ref(), cx);
        cx.notify();
    }

    pub fn toggle_change(&mut self, cx: &mut Context<Self>) {
        let Some(line) = self.ready() else {
            return;
        };
        let (start, end) = (line.suggestion.start_ms, line.suggestion.end_ms);
        self.changing = !self.changing;
        if self.changing {
            self.start_text = time_text(start);
            self.end_text = time_text(end);
            self.editing = EditField::Start;
            self.replace_on_type = true;
        }
        cx.notify();
    }

    fn edited_text(&mut self) -> &mut String {
        match self.editing {
            EditField::Start => &mut self.start_text,
            EditField::End => &mut self.end_text,
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = &ks.modifiers;
        let plain = !m.alt && !m.control && !m.shift && !m.platform;
        let alt_only = m.alt && !m.control && !m.shift && !m.platform;
        match ks.key.as_str() {
            "enter" if plain => self.step(true, cx),
            "c" if alt_only => self.toggle_change(cx),
            "s" if alt_only => self.step(false, cx),
            "escape" if plain && self.changing => {
                self.changing = false;
                cx.notify();
            }
            "escape" if plain => cx.emit(TimingAssistantEvent::Back),
            "tab" if self.changing && !m.alt && !m.control => {
                self.editing = if self.editing == EditField::Start {
                    EditField::End
                } else {
                    EditField::Start
                };
                self.replace_on_type = true;
                cx.notify();
            }
            "backspace" if self.changing => {
                if self.replace_on_type {
                    self.edited_text().clear();
                } else {
                    self.edited_text().pop();
                }
                self.replace_on_type = false;
                cx.notify();
            }
            _ if self.changing && !m.control && !m.alt && !m.platform => {
                let Some(ch) = ks.key_char.as_deref() else {
                    return;
                };
                if !ch
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == ':' || c == '.' || c == ',')
                {
                    return;
                }
                if self.replace_on_type {
                    self.edited_text().clear();
                    self.replace_on_type = false;
                }
                self.edited_text().push_str(ch);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// A button's action, except on Enter: the panel's own Enter already accepts the line.
fn on_press(
    cx: &Context<TimingAssistantView>,
    action: fn(&mut TimingAssistantView, &mut Context<TimingAssistantView>),
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    cx.listener(move |this, event: &ClickEvent, window, cx| {
        if matches!(event, ClickEvent::Keyboard(key) if matches!(key.button, KeyboardButton::Enter))
        {
            return;
        }
        window.focus(&this.focus_handle, cx);
        action(this, cx);
    })
}

pub(crate) struct TooltipText(pub(crate) SharedString);

impl Render for TooltipText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.0.clone())
    }
}

impl Render for TimingAssistantView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let text = colour_to_rgba(roles.text());
        let line_c = colour_to_rgba(roles.line());
        let i18n_entity = self.i18n.clone();
        let i18n = i18n_entity.read(cx).runtime();
        let narrow = self.width > 0.0 && self.width < NARROW_WIDTH_PX;
        let mut root = div()
            .id("timing-assistant")
            .key_context("TimingAssistant")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .size_full()
            .text_color(text)
            .child({
                let weak = cx.entity().downgrade();
                gpui::canvas(
                    move |bounds, _, cx| {
                        let w = f32::from(bounds.size.width);
                        if let Some(view) = weak.upgrade() {
                            view.update(cx, |v, cx| {
                                if (v.width - w).abs() > 0.5 {
                                    v.width = w;
                                    cx.notify();
                                }
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            });

        let Some(line) = self.ready().cloned() else {
            let msg = if self.finished {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(self.accepted as i64));
                args.set("arg2", FluentValue::from(self.skipped as i64));
                i18n.format("time-shift-no-more-lines-accepted-skipped", &args)
            } else {
                i18n.get("time-shift-select-a-line-to-time").into_owned()
            };
            return root.child(div().id("assistant-empty").text_color(muted).child(msg));
        };
        let s = line.suggestion;

        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(line.index as i64));
        args.set("arg2", FluentValue::from(line.count as i64));
        root = root
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("assistant-position")
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(i18n.format("time-shift-line-of", &args)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(muted)
                            .child(line.style.clone()),
                    ),
            )
            .child(
                div()
                    .p(px(6.0))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(line_c)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(line.text.clone()),
            )
            .child(strip(&line, &roles));

        let mono_family = UiFont::mono_family(cx);
        let mono = |s: String| {
            div()
                .font_family(mono_family.clone())
                .whitespace_nowrap()
                .child(s)
        };
        let edit_box = |this: &Self, field: EditField, value: &str| {
            let active = this.editing == field;
            let border = if active { roles.focus() } else { roles.line() };
            let mut cell = div()
                .id(match field {
                    EditField::Start => "assistant-start-edit",
                    EditField::End => "assistant-end-edit",
                })
                .w(px(CHANGE_FIELD_WIDTH_PX))
                .h(px(ThemeMetrics::CONTROL_HEIGHT))
                .px(px(4.0))
                .flex()
                .items_center()
                .bg(colour_to_rgba(roles.field()))
                .border_1()
                .border_color(colour_to_rgba(border))
                .rounded(px(ThemeMetrics::RADIUS))
                .font_family(mono_family.clone());
            if active && this.replace_on_type {
                cell = cell.child(
                    div()
                        .bg(colour_to_rgba(roles.select()))
                        .text_color(colour_to_rgba(roles.on_accent()))
                        .child(value.to_owned()),
                );
            } else {
                cell = cell.child(value.to_owned());
                if active {
                    cell = cell.child(div().w(px(1.0)).h(px(14.0)).bg(text));
                }
            }
            cell
        };
        let why = |id: &'static str, s: String| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .text_color(if narrow { muted } else { text })
                .child(s)
        };

        let start_why = reason_text(i18n, s.start_reason, s.start_frames, line.lead_in);
        let end_why = reason_text(i18n, s.end_reason, s.end_frames, line.lead_out);
        let labels = [
            i18n.get("time-shift-start").into_owned(),
            i18n.get("time-shift-end").into_owned(),
            i18n.get("time-shift-previous-end").into_owned(),
        ];
        let (now_head, suggested_head) = (
            i18n.get("time-shift-now").into_owned(),
            i18n.get("time-shift-suggested").into_owned(),
        );
        let shown_labels = if s.linked.is_some() { 3 } else { 2 };
        let label_w = labels[..shown_labels]
            .iter()
            .map(|l| text_width(window, l, false, cx))
            .fold(px(0.0), gpui::Pixels::max);
        let times_w = [s.start_before, s.end_before, s.start_ms, s.end_ms]
            .into_iter()
            .map(|t| text_width(window, &time_text(t), true, cx))
            .fold(px(0.0), gpui::Pixels::max);
        let now_w = times_w.max(text_width(window, &now_head, false, cx));
        let mut sug_w = times_w.max(text_width(window, &suggested_head, false, cx));
        if self.changing {
            sug_w = sug_w.max(px(CHANGE_FIELD_WIDTH_PX));
        }
        let arrow_w = text_width(window, "→", false, cx);
        let row = |label: String,
                   before: String,
                   after: gpui::AnyElement,
                   reason: gpui::AnyElement|
         -> gpui::AnyElement {
            let head = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_none()
                        .w(label_w)
                        .whitespace_nowrap()
                        .text_color(muted)
                        .child(label),
                )
                .child(div().flex_none().w(now_w).child(mono(before)))
                .child(div().flex_none().w(arrow_w).text_color(muted).child("→"))
                .child(div().flex_none().w(sug_w).child(after));
            if narrow {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(head)
                    .child(reason)
                    .into_any_element()
            } else {
                head.child(reason).into_any_element()
            }
        };
        let mut grid = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .text_color(muted)
                    .child(div().flex_none().w(label_w))
                    .child(div().flex_none().w(now_w).child(now_head))
                    .child(div().flex_none().w(arrow_w))
                    .child(div().flex_none().w(sug_w).child(suggested_head))
                    .when(!narrow, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .child(i18n.get("time-shift-why").into_owned()),
                        )
                    }),
            );
        let start_after = if self.changing {
            edit_box(self, EditField::Start, &self.start_text).into_any_element()
        } else {
            mono(time_text(s.start_ms))
                .id("assistant-start")
                .into_any_element()
        };
        let end_after = if self.changing {
            edit_box(self, EditField::End, &self.end_text).into_any_element()
        } else {
            mono(time_text(s.end_ms))
                .id("assistant-end")
                .into_any_element()
        };
        grid = grid
            .child(row(
                labels[0].clone(),
                time_text(s.start_before),
                start_after,
                why("assistant-start-why", start_why).into_any_element(),
            ))
            .child(row(
                labels[1].clone(),
                time_text(s.end_before),
                end_after,
                why("assistant-end-why", end_why).into_any_element(),
            ));
        if s.linked.is_some() {
            let gap = s.start_before - s.linked_end_before;
            let mut a = FluentArgs::new();
            a.set("arg1", FluentValue::from(gap.abs()));
            let link = if gap >= 0 {
                i18n.format("time-shift-linked-it-ended-ms-before", &a)
            } else {
                i18n.format("time-shift-linked-it-overlapped-this-line", &a)
            };
            grid = grid.child(row(
                labels[2].clone(),
                time_text(s.linked_end_before),
                mono(time_text(s.start_ms)).into_any_element(),
                why("assistant-link-why", link).into_any_element(),
            ));
        }
        root = root.child(grid);

        let change_label = if self.changing {
            i18n.get("time-shift-done").into_owned()
        } else {
            i18n.get("time-shift-change").into_owned()
        };
        root = root.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .child(
                    Button::new(
                        "assistant-accept",
                        i18n.get("time-shift-accept").into_owned(),
                    )
                    .kind(ButtonKind::Highlighted)
                    .icon("commit")
                    .tooltip(i18n.get("time-shift-accept-enter").into_owned())
                    .on_click(on_press(cx, |this, cx| this.step(true, cx))),
                )
                .child(
                    Button::new("assistant-change", change_label)
                        .icon("edit")
                        .tooltip(
                            i18n.get("time-shift-change-the-suggested-times-alt")
                                .into_owned(),
                        )
                        .on_click(on_press(cx, |this, cx| this.toggle_change(cx))),
                )
                .child(
                    Button::new("assistant-skip", i18n.get("time-shift-skip").into_owned())
                        .icon("chevron-right")
                        .tooltip(i18n.get("time-shift-skip-this-line-alt-s").into_owned())
                        .on_click(on_press(cx, |this, cx| this.step(false, cx))),
                ),
        );
        let mut tally = FluentArgs::new();
        tally.set("arg1", FluentValue::from(self.accepted as i64));
        tally.set("arg2", FluentValue::from(self.skipped as i64));
        root.child(
            div()
                .id("assistant-tally")
                .text_color(muted)
                .type_role(
                    TypeRole::pixels_less(1.0, 10.0, gpui::FontWeight::NORMAL),
                    cx,
                )
                .child(i18n.format("time-shift-accepted-skipped-each-accepted-line", &tally)),
        )
    }
}

fn strip(line: &AssistantLine, roles: &hikari_theme::Roles) -> impl IntoElement {
    let span = (line.window_end - line.window_start).max(1) as f32;
    let s = line.suggestion;
    let frac = |ms: i32| ((ms - line.window_start) as f32 / span).clamp(0.0, 1.0);
    let bar = |from: i32, to: i32| {
        let left = frac(from);
        let width = (frac(to) - left).max(0.0);
        (gpui::relative(left), gpui::relative(width))
    };
    let (before_left, before_w) = bar(s.start_before, s.end_before);
    let (after_left, after_w) = bar(s.start_ms, s.end_ms);
    let mut strip = div()
        .id("assistant-strip")
        .relative()
        .w_full()
        .h(px(34.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .child(
            div()
                .absolute()
                .top(px(6.0))
                .h(px(8.0))
                .left(before_left)
                .w(before_w)
                .min_w(px(2.0))
                .border_1()
                .border_color(colour_to_rgba(roles.muted())),
        )
        .child(
            div()
                .absolute()
                .top(px(18.0))
                .h(px(8.0))
                .left(after_left)
                .w(after_w)
                .min_w(px(2.0))
                .bg(colour_to_rgba(roles.accent())),
        );
    for &kf in &line.keyframes_ms {
        strip = strip.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(gpui::relative(frac(kf)))
                .ml(px(-1.0))
                .w(px(2.0))
                .bg(colour_to_rgba(roles.warning())),
        );
    }
    strip
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;

    const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\nStyle: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\nComment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,note\nDialogue: 0,0:00:04.00,0:00:05.00,Sign,,0,0,0,,sign\nDialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,,two\n";

    fn session() -> DocumentSession {
        DocumentSession::from_loaded(load_ass(SCRIPT.as_bytes()))
    }

    fn timing() -> VideoTiming {
        let pts = (0..250).map(|f| f * 40).collect();
        VideoTiming {
            timebase: LegacyTimebase::new(pts, 25.0),
            keyframes: vec![0, 23, 100, 200],
            frame: 0,
        }
    }

    #[test]
    fn assistant_counts_only_chosen_lines_and_steps_over_the_rest() {
        let mut session = session();
        let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
        let mut settings = ShiftTimesSettings {
            postprocessor: 8 | LEGACY_PANEL_BIT,
            keyframe_before_start: 200,
            keyframe_after_start: 200,
            which_lines: 5,
            styles: b"Default".to_vec(),
            ..ShiftTimesSettings::default()
        };
        session.set_selection(Selection::single(ids[0]));
        let AssistantSnapshot::Ready(first) = assistant_snapshot(&session, &timing(), &settings)
        else {
            panic!("first line is ready");
        };
        assert_eq!((first.index, first.count), (1, 2));
        assert_eq!(first.suggestion.start_ms, 900);
        assert_eq!(first.suggestion.start_reason, TimingReason::KeyframeBefore);
        assert_eq!(first.keyframes_ms, vec![0, 900]);
        assert_eq!((first.window_start, first.window_end), (0, 3500));

        let next = next_line_after_active(&session, &settings).expect("a next line");
        assert_eq!(next.active, Some(ids[3]));

        session.set_selection(Selection::single(ids[2]));
        assert_eq!(
            assistant_snapshot(&session, &timing(), &settings),
            AssistantSnapshot::Skipped { count: 2 }
        );
        settings.which_lines = 0;
        let AssistantSnapshot::Ready(sign) = assistant_snapshot(&session, &timing(), &settings)
        else {
            panic!("every line counts when no style filter applies");
        };
        assert_eq!((sign.index, sign.count), (2, 3));
    }

    #[test]
    fn changed_times_parse_like_the_qt_field() {
        assert_eq!(parse_time("0:00:01.50"), Some(1500));
        assert_eq!(parse_time(" 1:02:03,4 "), Some(3_723_400));
        assert_eq!(parse_time("0:00:07"), Some(7000));
        assert_eq!(parse_time("0:000:01.00"), None);
        assert_eq!(parse_time("999999:00:00"), None);
        assert_eq!(parse_time("0:-1:00"), None);
        assert_eq!(parse_time("0:00:01.123"), None);
        assert_eq!(time_text(3_723_400), "1:02:03.40");
    }
}
