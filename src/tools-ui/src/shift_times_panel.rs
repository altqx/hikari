use std::collections::BTreeSet;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Global, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, div, px, size, svg,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelInfo, PanelState,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{SettingsStorage as _, WindowId, find_setting};
use hikari_shell::controls::{Button, CheckBox, ComboBox, Segment, SegmentedButtons, TextField};
use hikari_shell::{
    I18nEntity, LocaleChanged, MediaSessionEntity, MediaSessionHandle, PanelDescriptor,
    PanelRegistration, SettingsEntity, SettingsHandle, UiFontStyled as _, WorkspaceEntity,
    WorkspaceHandle, active_theme, colour_to_rgba, empty_state_icon_asset_path,
};
use hikari_subtitle::decode_styles;
use hikari_theme::ThemeMetrics;
use hikari_tools::shift_times::{
    ShiftContext, ShiftFailure, ShiftOutcome, ShiftPlan, ShiftProblem, ShiftTimesSettings,
    apply_shift_profile, plan_shift, shift_profile_name, shift_profile_text, shift_times,
};
use hikari_tools::timebase::LegacyTimebase;

use gpui::prelude::*;
use serde_json::json;

use crate::timing_assistant::{TimingAssistantEvent, TimingAssistantView};

const BIT_FORWARD: i64 = 1;
const BIT_FROM_START_TIME: i64 = 2;
const BIT_MOVE_TO_VIDEO_TIME: i64 = 4;
const BIT_MOVE_TO_AUDIO_TIME: i64 = 8;
const BIT_BY_FRAMES: i64 = 16;
const BIT_TAG_TIMES: i64 = 32;
const BIT_CENTER_TIMES: i64 = 64;
const ALL_KNOWN_OPTION_BITS: i64 = 127;

pub fn pack_shift_options(settings: &ShiftTimesSettings, existing_bits: i64) -> i64 {
    let mut bits = existing_bits & !ALL_KNOWN_OPTION_BITS;
    if settings.forward {
        bits |= BIT_FORWARD;
    }
    if settings.from_start_time {
        bits |= BIT_FROM_START_TIME;
    }
    if settings.move_to_video_time {
        bits |= BIT_MOVE_TO_VIDEO_TIME;
    }
    if settings.move_to_audio_time {
        bits |= BIT_MOVE_TO_AUDIO_TIME;
    }
    if settings.by_frames {
        bits |= BIT_BY_FRAMES;
    }
    if settings.tag_times {
        bits |= BIT_TAG_TIMES;
    }
    if settings.center_times {
        bits |= BIT_CENTER_TIMES;
    }
    bits
}

pub fn load_shift_settings_from_store(settings: &SettingsEntity) -> ShiftTimesSettings {
    let mut out = ShiftTimesSettings {
        time_ms: 2000,
        forward: false,
        ..ShiftTimesSettings::default()
    };
    let user = settings.hub().user();
    let has_user = |id: &str| find_setting(id).and_then(|def| user.read(def)).is_some();
    if has_user("shiftTimes.options") {
        let bits = settings.integer("shiftTimes.options", WindowId(0));
        out.forward = (bits & BIT_FORWARD) != 0;
        out.from_start_time = (bits & BIT_FROM_START_TIME) != 0;
        out.move_to_video_time = (bits & BIT_MOVE_TO_VIDEO_TIME) != 0;
        out.move_to_audio_time = (bits & BIT_MOVE_TO_AUDIO_TIME) != 0;
        out.by_frames = (bits & BIT_BY_FRAMES) != 0;
        out.tag_times = (bits & BIT_TAG_TIMES) != 0;
        out.center_times = (bits & BIT_CENTER_TIMES) != 0;
    }
    if has_user("shiftTimes.time") {
        out.time_ms = settings.integer("shiftTimes.time", WindowId(0)) as i32;
    }
    if has_user("shiftTimes.whichLines") {
        out.which_lines = settings.integer("shiftTimes.whichLines", WindowId(0)) as i32;
    }
    if has_user("shiftTimes.whichTimes") {
        out.which_times = settings.integer("shiftTimes.whichTimes", WindowId(0)) as i32;
    }
    if has_user("shiftTimes.correctEndTimes") {
        out.correct_end_times = settings.integer("shiftTimes.correctEndTimes", WindowId(0)) as i32;
    }
    if has_user("shiftTimes.styles") {
        out.styles = settings.text("shiftTimes.styles", WindowId(0)).into_bytes();
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShiftStylesPopupState {
    pub opened: bool,
    pub names: Vec<String>,
    pub checked: BTreeSet<String>,
    snapshot_before_open: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NarrowShiftLayoutReport {
    pub panel_width: f32,
    pub mode_choice_right_edges: [f32; 3],
    pub any_mode_truncated: bool,
    pub preview_row_count: usize,
    pub preview_more_visible: bool,
    pub preview_end_right_edges: Vec<f32>,
}

pub const SHIFT_TIMES_PANEL_NAME: &str = "timing";
pub const SHIFT_TIMES_HOTKEY_COMMAND_ID: &str = "GLOBAL_SHIFT_TIMES";
pub const TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID: &str = "GLOBAL_TIMING_POSTPROCESSOR";
pub const SHOW_SHIFT_TIMES_COMMAND_ID: &str = "GLOBAL_SHOW_SHIFT_TIMES";
pub const SHOW_TIMING_POSTPROCESSOR_COMMAND_ID: &str = "GLOBAL_SHOW_TIMING_POSTPROCESSOR";

/// Shared Shift Times settings global used by both the Shift Times panel and the
/// `GLOBAL_SHIFT_TIMES` / `GLOBAL_TIMING_POSTPROCESSOR` hotkey handlers.
#[derive(Clone, Debug)]
pub struct ShiftTimesStateGlobal {
    pub settings: ShiftTimesSettings,
    pub active_shift_preset: String,
    pub active_postprocessor_preset: String,
    pub shift_presets: Vec<String>,
    pub postprocessor_presets: Vec<String>,
}

impl Default for ShiftTimesStateGlobal {
    fn default() -> Self {
        Self {
            settings: ShiftTimesSettings {
                time_ms: 2000,
                forward: false,
                ..ShiftTimesSettings::default()
            },
            active_shift_preset: String::new(),
            active_postprocessor_preset: String::new(),
            shift_presets: Vec::new(),
            postprocessor_presets: Vec::new(),
        }
    }
}

impl Global for ShiftTimesStateGlobal {}

impl ShiftTimesStateGlobal {
    pub fn shift_preset_names(&self) -> Vec<String> {
        self.shift_presets
            .iter()
            .map(|p| shift_profile_name(p).to_owned())
            .collect()
    }

    pub fn postprocessor_preset_names(&self) -> Vec<String> {
        self.postprocessor_presets
            .iter()
            .map(|p| shift_profile_name(p).to_owned())
            .collect()
    }

    pub fn preset_display_text(&self, postprocessor: bool) -> String {
        crate::with_bundled_i18n(|rt| self.preset_display_text_with(postprocessor, rt))
    }

    pub fn preset_display_text_with(&self, postprocessor: bool, i18n: &I18n) -> String {
        let active = if postprocessor {
            &self.active_postprocessor_preset
        } else {
            &self.active_shift_preset
        };
        let mut args = FluentArgs::new();
        if active.is_empty() {
            args.set(
                "arg1",
                FluentValue::from(i18n.get("time-shift-last-used").into_owned()),
            );
        } else {
            args.set("arg1", FluentValue::from(active.as_str()));
        }
        i18n.format("time-shift-preset-a24d0f5e", &args)
    }

    pub fn save_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let encoded = shift_profile_text(trimmed, &self.settings);
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        list.retain(|p| shift_profile_name(p) != trimmed);
        list.push(encoded);
        if postprocessor {
            self.active_postprocessor_preset = trimmed.to_owned();
        } else {
            self.active_shift_preset = trimmed.to_owned();
        }
        true
    }

    pub fn apply_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let list = if postprocessor {
            &self.postprocessor_presets
        } else {
            &self.shift_presets
        };
        let Some(encoded) = list.iter().find(|p| shift_profile_name(p) == name).cloned() else {
            return false;
        };
        self.settings = apply_shift_profile(&encoded, self.settings.clone());
        if postprocessor {
            self.active_postprocessor_preset = name.to_owned();
        } else {
            self.active_shift_preset = name.to_owned();
        }
        true
    }

    pub fn rename_preset(&mut self, postprocessor: bool, old: &str, new: &str) -> bool {
        let trimmed = new.trim();
        if trimmed.is_empty() {
            return false;
        }
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        let Some(pos) = list.iter().position(|p| shift_profile_name(p) == old) else {
            return false;
        };
        let loaded = apply_shift_profile(&list[pos], self.settings.clone());
        list[pos] = shift_profile_text(trimmed, &loaded);
        if postprocessor {
            if self.active_postprocessor_preset == old {
                self.active_postprocessor_preset = trimmed.to_owned();
            }
        } else if self.active_shift_preset == old {
            self.active_shift_preset = trimmed.to_owned();
        }
        true
    }

    pub fn delete_preset(&mut self, postprocessor: bool, name: &str) -> bool {
        let list = if postprocessor {
            &mut self.postprocessor_presets
        } else {
            &mut self.shift_presets
        };
        let before = list.len();
        list.retain(|p| shift_profile_name(p) != name);
        if list.len() == before {
            return false;
        }
        if postprocessor {
            if self.active_postprocessor_preset == name {
                self.active_postprocessor_preset.clear();
            }
        } else if self.active_shift_preset == name {
            self.active_shift_preset.clear();
        }
        true
    }
}

pub fn parse_ass_time_ms(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let mut parts = trimmed.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    let (s_str, cs_str) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let s: i64 = s_str.parse().ok()?;
    let cs: i64 = if cs_str.len() == 1 {
        cs_str.parse::<i64>().ok()? * 10
    } else {
        cs_str[..2.min(cs_str.len())].parse().ok()?
    };
    Some((((h * 60 + m) * 60 + s) * 1000 + cs * 10) as i32)
}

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

// MUST KILL: the audio panel's mark doesn't reach Shift times yet, and without one a shift would use the Amount.
fn no_audio_mark(settings: &ShiftTimesSettings) -> bool {
    settings.move_to_audio_time
}

/// Runs Shift Times or Timing Postprocessor directly on the active document using the
/// current [`ShiftTimesStateGlobal`] and `convert.timePerCharacter` setting.
pub fn run_shift_command(postprocessor: bool, cx: &mut App) -> Result<ShiftOutcome, String> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return Err("No workspace available.".to_owned());
    };
    let Some(session_entity) = ws.read(cx).active_session_entity() else {
        return Err(crate::with_app_i18n(cx, |rt| {
            rt.get("time-shift-no-document-open").into_owned()
        }));
    };
    let mut settings = cx
        .try_global::<ShiftTimesStateGlobal>()
        .map(|g| g.settings.clone())
        .unwrap_or_default();
    if let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.time_per_character = store
            .read(cx)
            .integer("convert.timePerCharacter", WindowId(0))
            as i32;
    }
    if !postprocessor {
        settings.postprocessor = 0;
    } else if settings.postprocessor == 0 {
        return Ok(ShiftOutcome::default());
    }
    if !postprocessor && no_audio_mark(&settings) {
        return Ok(ShiftOutcome::default());
    }

    let media_handle = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
    let (timebase, keyframes, video_frame) = match media_handle.as_ref() {
        Some(handle) => {
            let m = handle.read(cx);
            let tb = build_shift_timebase(Some(m));
            let kf = m.timeline().keyframes().to_vec();
            let vf = m.current_frame().map(|f| f as i32);
            (tb, kf, vf)
        }
        None => (None, Vec::new(), None),
    };
    let video_start_ms = timebase
        .as_ref()
        .and_then(|tb| video_frame.map(|f| tb.start_time_for(f)));
    let video_end_ms = timebase
        .as_ref()
        .and_then(|tb| video_frame.map(|f| tb.end_time_for(f)));

    let step_name = crate::with_app_i18n(cx, |rt| {
        let key = if postprocessor {
            "time-shift-timing-postprocessor"
        } else {
            "time-shift-shift-times"
        };
        rt.get(key).into_owned()
    });
    let ctx = ShiftContext {
        timebase: timebase.as_ref(),
        video_frame,
        video_frame_start_ms: video_start_ms,
        video_frame_end_ms: video_end_ms,
        audio_mark_ms: None,
        keyframes: &keyframes,
    };

    session_entity
        .update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                shift_times(session, &settings, &ctx, None, step_name.as_bytes())
            })
        })
        .map_err(|e| format!("{e:?}"))
}

/// Interactive L3 GPUI Shift Times & Timing Postprocessor panel.
pub struct ShiftTimesPanelView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    i18n: Entity<I18nEntity>,
    media: Option<Entity<MediaSessionEntity>>,
    postprocessor_mode: bool,
    open: bool,
    styles_popup: ShiftStylesPopupState,
    widgets: Option<ShiftWidgets>,
    widget_subs: Vec<Subscription>,
    assistant: Entity<TimingAssistantView>,
    assistant_mode: bool,
    _i18n_sub: Subscription,
    _assistant_sub: Subscription,
}

struct ShiftTimesPanelHandle(WeakEntity<ShiftTimesPanelView>);

impl Global for ShiftTimesPanelHandle {}

/// Turns the built Shift Times panel to its Timing assistant page and focuses it.
pub fn open_timing_assistant(window: &mut Window, cx: &mut App) -> bool {
    let Some(panel) = cx
        .try_global::<ShiftTimesPanelHandle>()
        .and_then(|h| h.0.upgrade())
    else {
        return false;
    };
    panel.update(cx, |p, cx| p.open_assistant(window, cx));
    true
}

impl EventEmitter<PanelEvent> for ShiftTimesPanelView {}

impl Focusable for ShiftTimesPanelView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.assistant_mode {
            self.assistant.focus_handle(cx)
        } else {
            self.focus_handle.clone()
        }
    }
}

impl ShiftTimesPanelView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        media: Option<Entity<MediaSessionEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = load_shift_settings_from_store(settings.read(cx));
        cx.set_global(ShiftTimesStateGlobal {
            settings: initial,
            ..ShiftTimesStateGlobal::default()
        });
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        let assistant = cx.new(|cx| TimingAssistantView::new(i18n.clone(), cx));
        let _assistant_sub = cx.subscribe(&assistant, |this, _, ev, cx| match ev {
            TimingAssistantEvent::Back => this.back_to_rules(cx),
        });
        cx.set_global(ShiftTimesPanelHandle(cx.entity().downgrade()));
        Self {
            focus_handle: cx.focus_handle(),
            workspace,
            settings,
            i18n,
            media,
            postprocessor_mode: false,
            open: false,
            styles_popup: ShiftStylesPopupState::default(),
            widgets: None,
            widget_subs: Vec::new(),
            assistant,
            assistant_mode: false,
            _i18n_sub,
            _assistant_sub,
        }
    }

    pub fn is_assistant_open(&self) -> bool {
        self.assistant_mode
    }

    pub fn assistant(&self) -> &Entity<TimingAssistantView> {
        &self.assistant
    }

    pub fn open_assistant(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.postprocessor_mode = true;
        self.assistant_mode = true;
        self.open = true;
        self.assistant
            .update(cx, |a, cx| a.restart(Some(window), cx));
        cx.notify();
    }

    fn back_to_rules(&mut self, cx: &mut Context<Self>) {
        self.assistant_mode = false;
        self.assistant.update(cx, |a, cx| a.set_active(false, cx));
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open_shift(&mut self, cx: &mut Context<Self>) {
        self.postprocessor_mode = false;
        self.open = true;
        cx.notify();
    }

    pub fn open_postprocessor(&mut self, cx: &mut Context<Self>) {
        self.postprocessor_mode = true;
        self.open = true;
        cx.notify();
    }

    pub fn shift_settings<'a>(&self, cx: &'a App) -> &'a ShiftTimesSettings {
        &cx.global::<ShiftTimesStateGlobal>().settings
    }

    fn persist_shift_settings(&self, snapshot: &ShiftTimesSettings, cx: &mut Context<Self>) {
        let prev_bits = self
            .settings
            .read(cx)
            .integer("shiftTimes.options", WindowId(0));
        let next_bits = pack_shift_options(snapshot, prev_bits);
        let time_ms = i64::from(snapshot.time_ms);
        let which_lines = i64::from(snapshot.which_lines);
        let which_times = i64::from(snapshot.which_times);
        let correct_end = i64::from(snapshot.correct_end_times);
        let styles = String::from_utf8_lossy(&snapshot.styles).into_owned();
        self.settings.update(cx, |s, cx| {
            let _ = s.set("shiftTimes.options", next_bits, cx);
            let _ = s.set("shiftTimes.time", time_ms, cx);
            let _ = s.set("shiftTimes.whichLines", which_lines, cx);
            let _ = s.set("shiftTimes.whichTimes", which_times, cx);
            let _ = s.set("shiftTimes.correctEndTimes", correct_end, cx);
            let _ = s.set("shiftTimes.styles", styles, cx);
        });
    }

    pub fn update_shift_settings(
        &mut self,
        f: impl FnOnce(&mut ShiftTimesSettings),
        cx: &mut Context<Self>,
    ) {
        let snapshot = cx.update_global::<ShiftTimesStateGlobal, _>(|state, _| {
            f(&mut state.settings);
            state.active_shift_preset.clear();
            state.settings.clone()
        });
        self.persist_shift_settings(&snapshot, cx);
        cx.notify();
    }

    pub fn choose_styles_visible(&self, cx: &App) -> bool {
        self.shift_settings(cx).which_lines == 5
    }

    pub fn styles_popup(&self) -> &ShiftStylesPopupState {
        &self.styles_popup
    }

    pub fn styles_text(&self, cx: &App) -> String {
        String::from_utf8_lossy(&self.shift_settings(cx).styles).into_owned()
    }

    pub fn open_styles_popup(&mut self, cx: &mut Context<Self>) {
        let mut names = BTreeSet::new();
        if let Some(session_entity) = self.workspace.read(cx).active_session_entity() {
            let doc = session_entity.read(cx).document();
            for st in decode_styles(doc) {
                if !st.name.is_empty() {
                    names.insert(String::from_utf8_lossy(&st.name).into_owned());
                }
            }
        }
        let current = self.shift_settings(cx).styles.clone();
        let checked: BTreeSet<String> = String::from_utf8_lossy(&current)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        self.styles_popup = ShiftStylesPopupState {
            opened: true,
            names: names.into_iter().collect(),
            checked,
            snapshot_before_open: current,
        };
        cx.notify();
    }

    pub fn toggle_style_choice(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.styles_popup.checked.remove(name) {
            self.styles_popup.checked.insert(name.to_owned());
        }
        let joined: String = self
            .styles_popup
            .checked
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(",");
        self.update_shift_settings(|s| s.styles = joined.into_bytes(), cx);
    }

    pub fn keep_styles_popup(&mut self, cx: &mut Context<Self>) {
        self.styles_popup.opened = false;
        cx.notify();
    }

    pub fn revert_styles_popup(&mut self, cx: &mut Context<Self>) {
        let prev = self.styles_popup.snapshot_before_open.clone();
        self.styles_popup.opened = false;
        self.update_shift_settings(|s| s.styles = prev, cx);
    }

    pub fn has_exact_timebase(&self, cx: &App) -> bool {
        self.video_target_enabled(cx)
    }

    pub fn frames_need_video_visible(&self, cx: &App) -> bool {
        self.shift_settings(cx).by_frames && !self.has_exact_timebase(cx)
    }

    pub fn end_need_video_visible(&self, cx: &App) -> bool {
        self.shift_settings(cx).correct_end_times != 0 && !self.has_exact_timebase(cx)
    }

    pub fn center_need_video_visible(&self, cx: &App) -> bool {
        self.shift_settings(cx).center_times && !self.has_exact_timebase(cx)
    }

    pub fn center_times_label(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("time-shift-centre-times-within-frames")
            .into_owned()
    }

    pub fn open_video_label(&self, cx: &App) -> String {
        self.i18n.read(cx).get("time-shift-open-video").into_owned()
    }

    pub fn preview_result(&self, cx: &App) -> Option<Result<ShiftPlan, ShiftFailure>> {
        let session_entity = self.workspace.read(cx).active_session_entity()?;
        let mut settings = cx.global::<ShiftTimesStateGlobal>().settings.clone();
        settings.time_per_character =
            self.settings
                .read(cx)
                .integer("convert.timePerCharacter", WindowId(0)) as i32;
        if !self.postprocessor_mode {
            settings.postprocessor = 0;
        }
        let (timebase, keyframes, video_frame) = match self.media.as_ref() {
            Some(handle) => {
                let m = handle.read(cx);
                let tb = build_shift_timebase(Some(m));
                let kf = m.timeline().keyframes().to_vec();
                let vf = m.current_frame().map(|f| f as i32);
                (tb, kf, vf)
            }
            None => (None, Vec::new(), None),
        };
        let video_start_ms = timebase
            .as_ref()
            .and_then(|tb| video_frame.map(|f| tb.start_time_for(f)));
        let video_end_ms = timebase
            .as_ref()
            .and_then(|tb| video_frame.map(|f| tb.end_time_for(f)));
        let ctx = ShiftContext {
            timebase: timebase.as_ref(),
            video_frame,
            video_frame_start_ms: video_start_ms,
            video_frame_end_ms: video_end_ms,
            audio_mark_ms: None,
            keyframes: &keyframes,
        };
        Some(plan_shift(
            session_entity.read(cx).session(),
            &settings,
            &ctx,
            None,
        ))
    }

    pub fn narrow_layout_report(&self, panel_width: f32, cx: &App) -> NarrowShiftLayoutReport {
        let padding = 16.0_f32;
        let inner = (panel_width - padding).max(0.0);
        let col_gap = 6.0_f32;
        let choice_w = ((inner - col_gap * 2.0) / 3.0).max(0.0);
        let right_edges = [
            padding * 0.5 + choice_w,
            padding * 0.5 + choice_w * 2.0 + col_gap,
            padding * 0.5 + choice_w * 3.0 + col_gap * 2.0,
        ];
        let any_mode_truncated = choice_w < 72.0;
        let rows = self.preview_plan(cx).map(|p| p.lines.len()).unwrap_or(0);
        let shown = rows.min(6);
        let end_right_edges = vec![inner.min(260.0); shown];
        NarrowShiftLayoutReport {
            panel_width,
            mode_choice_right_edges: right_edges,
            any_mode_truncated,
            preview_row_count: shown,
            preview_more_visible: rows > 6,
            preview_end_right_edges: end_right_edges,
        }
    }

    pub fn set_time_text(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(ms) = parse_ass_time_ms(text) else {
            return false;
        };
        self.update_shift_settings(|s| s.time_ms = ms, cx);
        true
    }

    pub fn video_target_enabled(&self, cx: &App) -> bool {
        let Some(media) = &self.media else {
            return false;
        };
        has_shift_timebase(media.read(cx))
    }

    pub fn video_target_label(&self, cx: &App) -> Option<String> {
        let state = cx.global::<ShiftTimesStateGlobal>();
        if !state.settings.move_to_video_time {
            return None;
        }
        let media = self.media.as_ref()?;
        let tb = build_shift_timebase(Some(media.read(cx)))?;
        let frame = media.read(cx).current_frame().unwrap_or(0) as i32;
        let ms = tb.start_time_for(frame);
        let i18n = self.i18n.read(cx);
        let mut ms_args = FluentArgs::new();
        ms_args.set("arg1", FluentValue::from(i64::from(ms)));
        let ms_text = i18n.format("time-shift-ms", &ms_args);
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(ms_text));
        Some(i18n.format("time-shift-to-the-video-at", &args))
    }

    pub fn preview_plan(&self, cx: &App) -> Option<ShiftPlan> {
        self.preview_result(cx).and_then(Result::ok)
    }

    pub fn can_apply(&self, cx: &App) -> bool {
        !no_audio_mark(self.shift_settings(cx)) && self.preview_plan(cx).is_some()
    }

    pub fn preview_status_is_error(&self, cx: &App) -> bool {
        matches!(self.preview_result(cx), Some(Err(_)))
    }

    pub fn preview_status_text(&self, cx: &App) -> String {
        match self.preview_result(cx) {
            Some(Ok(plan)) => {
                let changed = plan.lines.iter().filter(|l| l.changed()).count();
                let i18n = self.i18n.read(cx);
                if changed == 0 {
                    i18n.get("time-shift-no-line-changes").into_owned()
                } else {
                    let mut args = FluentArgs::new();
                    args.set("count", FluentValue::from(changed as i64));
                    i18n.format("time-shift-changes-line-s", &args)
                }
            }
            Some(Err(ShiftFailure::Problem(ShiftProblem::NoStylesChosen))) => self
                .i18n
                .read(cx)
                .get("time-shift-no-styles-selected-for-time")
                .into_owned(),
            Some(Err(ShiftFailure::Problem(ShiftProblem::NoLinesSelected))) => self
                .i18n
                .read(cx)
                .get("time-shift-no-lines-selected-for-shifting")
                .into_owned(),
            Some(Err(ShiftFailure::Problem(ShiftProblem::NoExactTimebase))) => {
                self.i18n.read(cx).get("time-shift-open-video").into_owned()
            }
            Some(Err(ShiftFailure::Refusal(_))) | None => String::new(),
        }
    }

    pub fn apply_button_text(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        if self.postprocessor_mode {
            i18n.get("time-shift-apply").into_owned()
        } else {
            match self.preview_plan(cx) {
                Some(plan) => {
                    let changed = plan.lines.iter().filter(|l| l.changed()).count();
                    let mut args = FluentArgs::new();
                    args.set("count", FluentValue::from(changed as i64));
                    i18n.format("time-shift-shift-line-s", &args)
                }
                None => i18n.get("time-shift-shift").into_owned(),
            }
        }
    }

    pub fn apply(&mut self, cx: &mut Context<Self>) -> Result<ShiftOutcome, String> {
        let res = run_shift_command(self.postprocessor_mode, cx);
        cx.notify();
        res
    }
}

impl BasePanel for ShiftTimesPanelView {
    fn panel_name(&self) -> &'static str {
        SHIFT_TIMES_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        let mut state = PanelState::new(SHIFT_TIMES_PANEL_NAME);
        state.info = PanelInfo::panel(json!({
            "postprocessor": self.postprocessor_mode,
            "assistant": self.assistant_mode,
        }));
        state
    }
}

impl Panel for ShiftTimesPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(
            self.i18n
                .read(cx)
                .get("time-shift-shift-times")
                .into_owned(),
        )
    }
}

fn ass_time_text(ms: i32) -> String {
    let cs = (ms.max(0) + 5) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

pub(crate) struct ShiftWidgets {
    amount: Entity<InputState>,
}

impl ShiftTimesPanelView {
    fn shift_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &ShiftWidgets {
        if self.widgets.is_none() {
            let s = self.shift_settings(cx).clone();
            let amount_text = if s.by_frames {
                s.frames.to_string()
            } else {
                ass_time_text(s.time_ms)
            };
            let amount = cx.new(|cx| InputState::new(window, cx).default_value(amount_text));
            self.widget_subs = vec![cx.subscribe_in(
                &amount,
                window,
                |this, field, event: &InputEvent, _window, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let text = field.read(cx).value().to_string();
                    if this.shift_settings(cx).by_frames {
                        let frames = text.trim().parse::<i32>().unwrap_or(0).max(0);
                        this.update_shift_settings(|s| s.frames = frames, cx);
                    } else {
                        this.set_time_text(&text, cx);
                    }
                },
            )];
            self.widgets = Some(ShiftWidgets { amount });
        }
        self.widgets.as_ref().expect("built above")
    }

    fn reset_amount_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = self.shift_settings(cx).clone();
        let text = if s.by_frames {
            s.frames.to_string()
        } else {
            ass_time_text(s.time_ms)
        };
        let amount = self.shift_widgets(window, cx).amount.clone();
        amount.update(cx, |f, cx| f.set_value(text, window, cx));
    }
}

impl ShiftTimesPanelView {
    fn render_assistant_page(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let roles = active_theme(cx).roles;
        let (back, title) = {
            let i18n = self.i18n.read(cx);
            (
                SharedString::from(i18n.get("time-shift-back").into_owned()),
                i18n.get("time-shift-timing-assistant").into_owned(),
            )
        };
        let mut back_button = div()
            .id("timing-assistant-back")
            .size(px(ThemeMetrics::CONTROL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .hover(move |s| s.bg(colour_to_rgba(roles.hover())))
            .tooltip(move |_, cx| {
                let back = back.clone();
                cx.new(|_| crate::timing_assistant::TooltipText(back))
                    .into()
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.back_to_rules(cx)),
            );
        if let Some(path) = empty_state_icon_asset_path("chevron-left") {
            back_button = back_button.child(
                svg()
                    .path(path)
                    .size(px(16.0))
                    .text_color(colour_to_rgba(roles.text())),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(colour_to_rgba(roles.background()))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(8.0))
                    .pl(px(8.0))
                    .pr(px(12.0))
                    .child(back_button)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .m(px(12.0))
                    .child(self.assistant.clone()),
            )
            .into_any_element()
    }
}

impl Render for ShiftTimesPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.assistant_mode {
            return self.render_assistant_page(cx);
        }
        let amount_box = self.shift_widgets(window, cx).amount.clone();
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let danger = colour_to_rgba(roles.danger());
        let t = |key: &str, cx: &App| {
            SharedString::from(crate::with_app_i18n(cx, |i| i.get(key).into_owned()))
        };
        let s = self.shift_settings(cx).clone();
        let shift_by = if s.move_to_video_time {
            1
        } else if s.move_to_audio_time {
            2
        } else {
            0
        };
        let weak = cx.entity().downgrade();
        let choice = |id: &'static str, keys: &[&str], current: i32, cx: &App| {
            let items: Vec<SharedString> = keys.iter().map(|k| t(k, cx)).collect();
            let current = usize::try_from(current).unwrap_or(0).min(items.len() - 1);
            ComboBox::new(id, items, Some(current))
        };
        let lines_box = choice(
            "shiftLines",
            &[
                "time-shift-all-lines",
                "time-shift-selected-lines",
                "time-shift-selected-line-and-below",
                "time-shift-starting-at-or-after-the",
                "time-shift-starting-at-or-before-the",
                "time-shift-lines-in-chosen-styles",
            ],
            s.which_lines,
            cx,
        )
        .aria_label(t("time-shift-lines", cx))
        .on_select({
            let weak = weak.clone();
            move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.update_shift_settings(|s| s.which_lines = i as i32, cx);
                    if i == 5 {
                        this.open_styles_popup(cx);
                    }
                });
            }
        });
        let end_box = choice(
            "shiftEndTimes",
            &[
                "time-shift-leave-as-they-are",
                "time-shift-fix-overlaps",
                "time-shift-recalculate-from-text-length",
            ],
            s.correct_end_times,
            cx,
        )
        .aria_label(t("time-shift-end-times", cx))
        .on_select({
            let weak = weak.clone();
            move |i, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.update_shift_settings(|s| s.correct_end_times = i as i32, cx);
                });
            }
        });
        let video_known = self.video_target_enabled(cx);
        let segment_enabled = move |id: &str, i: usize| match (id, i) {
            ("shiftBy", 1) => video_known || shift_by == 1,
            ("shiftBy", 2) => shift_by == 2,
            _ => true,
        };
        let seg = |id: &'static str,
                   labels: Vec<SharedString>,
                   current: usize,
                   set: fn(&mut ShiftTimesSettings, usize)| {
            let weak = weak.clone();
            let segments = labels
                .into_iter()
                .enumerate()
                .map(|(i, text)| Segment::new(text).enabled(segment_enabled(id, i)))
                .collect();
            SegmentedButtons::new(id, segments, current).on_activate(move |i, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.update_shift_settings(|s| set(s, i), cx);
                    this.reset_amount_text(window, cx);
                });
            })
        };
        let label =
            |text: SharedString| div().w(px(72.0)).flex_none().text_color(muted).child(text);
        let row = |l: SharedString, content: gpui::AnyElement| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(label(l))
                .child(div().flex_1().min_w(px(0.0)).child(content))
        };
        let mut form = div().flex().flex_col().gap(px(8.0)).p(px(8.0)).child(row(
            t("time-shift-shift-by", cx),
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(seg(
                    "shiftBy",
                    vec![
                        t("time-shift-amount", cx),
                        t("time-shift-to-video", cx),
                        t("time-shift-to-audio-mark", cx),
                    ],
                    shift_by,
                    |s, i| {
                        s.move_to_video_time = i == 1;
                        s.move_to_audio_time = i == 2;
                    },
                ))
                .into_any_element(),
        ));
        if shift_by != 0 {
            form = form.child(row(
                t("time-shift-move", cx),
                seg(
                    "shiftMoveWhich",
                    vec![t("time-shift-start", cx), t("time-shift-end", cx)],
                    usize::from(!s.from_start_time),
                    |s, i| s.from_start_time = i == 0,
                )
                .into_any_element(),
            ));
            if let Some(target) = self.video_target_label(cx) {
                form = form.child(row(
                    SharedString::default(),
                    div().child(target).into_any_element(),
                ));
            }
        }
        let amount_label = if shift_by == 0 {
            t("time-shift-amount", cx)
        } else {
            t("time-shift-plus", cx)
        };
        form = form.child(row(
            amount_label.clone(),
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div().flex_1().child(
                        TextField::new("shiftAmount", &amount_box)
                            .aria_label(amount_label)
                            .font(
                                crate::qt_controls::mono_font_family(cx),
                                hikari_shell::UiFont::current(cx).size.into(),
                            ),
                    ),
                )
                .child(seg(
                    "shiftUnit",
                    vec![t("time-shift-time", cx), t("time-shift-frames", cx)],
                    usize::from(s.by_frames),
                    |s, i| s.by_frames = i == 1,
                ))
                .into_any_element(),
        ));
        if self.frames_need_video_visible(cx) {
            form = form.child(row(
                SharedString::default(),
                div()
                    .text_color(muted)
                    .child(t("time-shift-frames-need-a-video", cx))
                    .into_any_element(),
            ));
        }
        form = form
            .child(row(
                t("time-shift-direction", cx),
                seg(
                    "shiftDirection",
                    vec![t("time-shift-later", cx), t("time-shift-earlier", cx)],
                    usize::from(!s.forward),
                    |s, i| s.forward = i == 0,
                )
                .into_any_element(),
            ))
            .child(row(t("time-shift-lines", cx), lines_box.into_any_element()))
            .child(row(
                t("time-shift-times", cx),
                seg(
                    "shiftWhichTimes",
                    vec![
                        t("time-shift-both", cx),
                        t("time-shift-start", cx),
                        t("time-shift-end", cx),
                    ],
                    s.which_times.clamp(0, 2) as usize,
                    |s, i| s.which_times = i as i32,
                )
                .into_any_element(),
            ))
            .child(row(
                t("time-shift-end-times", cx),
                end_box.into_any_element(),
            ));
        if self.end_need_video_visible(cx) {
            form = form.child(row(
                SharedString::default(),
                div()
                    .text_color(muted)
                    .child(t("time-shift-the-rules-need-a-video", cx))
                    .into_any_element(),
            ));
        }
        let mut tag_args = FluentArgs::new();
        tag_args.set("arg1", FluentValue::from("\\move"));
        tag_args.set("arg2", FluentValue::from("\\t"));
        tag_args.set("arg3", FluentValue::from("\\fad"));
        let tag_label =
            crate::with_app_i18n(cx, |i| i.format("time-shift-move-tag-times-too", &tag_args));
        form = form
            .child(
                CheckBox::new("shiftTagTimes", tag_label)
                    .checked(s.tag_times)
                    .on_toggle({
                        let weak = weak.clone();
                        move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.update_shift_settings(|s| s.tag_times = on, cx)
                            });
                        }
                    }),
            )
            .child(
                CheckBox::new("shiftCenterTimes", self.center_times_label(cx))
                    .checked(s.center_times)
                    .on_toggle({
                        let weak = weak.clone();
                        move |on, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.update_shift_settings(|s| s.center_times = on, cx)
                            });
                        }
                    }),
            );

        let status = self.preview_status_text(cx);
        let is_error = self.preview_status_is_error(cx);
        let plan = self.preview_plan(cx);
        let mut preview = div().flex().flex_col().flex_1().min_h(px(0.0));
        preview = preview.child(
            div()
                .p(px(8.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(if is_error {
                    danger
                } else {
                    colour_to_rgba(roles.text())
                })
                .child(status),
        );
        if let Some(plan) = plan.as_ref() {
            let changed: Vec<_> = plan.lines.iter().filter(|l| l.changed()).collect();
            let shown = changed.len().min(200);
            let mut list = div()
                .id("shiftPreviewList")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .px(px(8.0))
                .flex()
                .flex_col()
                .gap(px(4.0));
            for line in changed.iter().take(shown) {
                let start = if line.start != line.start_before {
                    format!(
                        "{} → {}",
                        ass_time_text(line.start_before),
                        ass_time_text(line.start)
                    )
                } else {
                    ass_time_text(line.start)
                };
                let end = if line.end != line.end_before {
                    format!(
                        "{} → {}",
                        ass_time_text(line.end_before),
                        ass_time_text(line.end)
                    )
                } else {
                    ass_time_text(line.end)
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(36.0))
                                .flex()
                                .justify_end()
                                .text_color(muted)
                                .child(format!("{}", line.row + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(8.0))
                                .font_family(crate::qt_controls::mono_font_family(cx))
                                .child(start)
                                .child(end),
                        ),
                );
            }
            preview = preview.child(list);
        }
        let apply_label = self.apply_button_text(cx);
        let can_apply = self.can_apply(cx);
        let step_name = t("time-shift-shift-times", cx);
        let mut undo_args = FluentArgs::new();
        undo_args.set("arg1", FluentValue::from(step_name.to_string()));
        let undo = crate::with_app_i18n(cx, |i| i.format("time-shift-one-undo-step", &undo_args));
        preview = preview.child(
            div()
                .p(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().text_color(muted).child(undo))
                .child(
                    Button::new("shiftApply", apply_label)
                        .primary()
                        .disabled(!can_apply)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = this.apply(cx);
                        })),
                ),
        );
        div()
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .ui_font(cx)
            .bg(colour_to_rgba(roles.field()))
            .text_color(colour_to_rgba(roles.text()))
            .child(form)
            .child(div().h(px(1.0)).w_full().bg(colour_to_rgba(roles.line())))
            .child(preview)
            .into_any_element()
    }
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
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let media = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone());
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity =
            cx.new(|cx| ShiftTimesPanelView::new(workspace, settings, i18n.clone(), media, cx));
        DockPanelEntry::new(meta, entity)
    }
}
