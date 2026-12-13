use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _,
    Render, ScrollDelta, ScrollEvent, SharedString, Styled as _, Subscription, Window, div, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    I18nEntity, Keymap, KeymapHandle, LocaleChanged, SettingsChanged, SettingsHandle, active_theme,
    colour_to_rgba,
};
use hikari_video::fullscreen::{
    FullscreenBarMode, FullscreenBarPosition, FullscreenBarState, FullscreenMode,
    FullscreenProgressBar, MonitorRect, fullscreen_bar_mode, fullscreen_bar_position,
    fullscreen_bar_shown, fullscreen_idle, fullscreen_line_input, fullscreen_line_text,
    fullscreen_mode, fullscreen_monitor, fullscreen_monitor_entries, fullscreen_one_row,
    fullscreen_owned_by_main_window, fullscreen_pointer_hidden, fullscreen_progress_bar,
    fullscreen_progress_text, fullscreen_strip_reserved, fullscreen_timecode,
    next_fullscreen_bar_mode,
};
use hikari_video::view_model::{video_volume_gain, video_volume_wheel_step};

use crate::commands::{
    active_video_fullscreen, clear_active_video_fullscreen, set_active_video_fullscreen,
};
use crate::context_menu::{
    VideoContextMenuInputs, VideoContextMenuModel, VideoFilterEntry, build_video_context_menu,
};
use crate::source::{VideoFrameSource, VideoFrameSourceHandle, VideoSourceMeta};
use crate::stage::{StagePaintInput, StagePaintStats, StageShared, VideoStageElement};
use crate::view::VideoPanelView;

/// Height of the fullscreen bottom control strip when docked below the picture (`Below` mode).
pub const FULLSCREEN_STRIP_BELOW_HEIGHT: f32 = 112.0;

/// Compact height of the fullscreen bottom control strip when overlaid over the picture (`Over`).
pub const FULLSCREEN_STRIP_OVER_HEIGHT: f32 = 72.0;

/// Minimum volume step representing muted / silent floor on the `-86..=0` volume slider.
pub const VIDEO_VOLUME_MIN_STEP: i32 = -86;

/// Monitor descriptor used to place the fullscreen window and report DPR/geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct FullscreenMonitorInfo {
    pub name: String,
    pub rect: MonitorRect,
    pub scale_factor: f64,
}

impl FullscreenMonitorInfo {
    pub fn new(name: impl Into<String>, rect: MonitorRect, scale_factor: f64) -> Self {
        Self {
            name: name.into(),
            rect,
            scale_factor: if scale_factor.is_finite() && scale_factor > 0.0 {
                scale_factor
            } else {
                1.0
            },
        }
    }
}

/// Active focus landmark inside the fullscreen window (cycled with `F6` / `Shift+F6`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FullscreenFocusTarget {
    #[default]
    Keys,
    LeadingLine,
    PreviousFrame,
    Typeset,
    LineBoxText,
    JumpToField,
}

/// Host-level side effect requested by fullscreen chrome (opening Editor, Log, or Settings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FullscreenHostAction {
    OpenEditor { select_visible_line: bool },
    SelectVisibleLine { commit_editor: bool },
    OpenLog,
    OpenSettings,
    OpenFullscreenSettings,
}

/// Toast notification displayed on top of the fullscreen surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenToast {
    pub level: String,
    pub title: String,
    pub message: String,
    pub details: String,
}

/// Localized descriptor for a button inside the fullscreen control strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenStripButton {
    pub id: &'static str,
    pub display_mode: i32,
    pub icon_role: &'static str,
    pub accessible_name: String,
    pub tooltip: String,
    pub description: String,
}

/// Strip context menu model (`Bar position`, `Show bar`, `Full-screen settings…`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenStripMenuModel {
    pub opened: bool,
    pub position_title: String,
    pub show_title: String,
    pub settings_text: String,
    pub position_below_checked: bool,
    pub position_over_checked: bool,
    pub mode_auto_text: String,
    pub mode_always_text: String,
    pub mode_never_text: String,
    pub mode_auto_checked: bool,
    pub mode_always_checked: bool,
    pub mode_never_checked: bool,
}

/// Audio output device menu opened by right-clicking the fullscreen speaker button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenAudioMenuModel {
    pub opened: bool,
    pub devices: Vec<String>,
    pub active_device: usize,
    pub has_volume_slider: bool,
    pub has_linked_volume_toggle: bool,
}

/// Subtitle line record used by fullscreen strip presentation and the Typesetting line box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullscreenSubtitleLine {
    pub id: u64,
    pub number: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: String,
    pub actor: String,
    pub text: String,
    pub translation: Option<String>,
}

/// Live presentation helper computing `videoText` and `videoTimes` for translation mode and
/// `video.disableLiveEditing`.
#[derive(Clone, Debug, Default)]
pub struct VideoLinePresentation {
    pub translation_mode: bool,
    pub disable_live_editing: bool,
    committed: Option<FullscreenSubtitleLine>,
    draft_text: Option<String>,
    draft_start_ms: Option<i64>,
    draft_end_ms: Option<i64>,
}

impl VideoLinePresentation {
    pub fn set_line(&mut self, line: Option<FullscreenSubtitleLine>) {
        self.committed = line;
        self.draft_text = None;
        self.draft_start_ms = None;
        self.draft_end_ms = None;
    }

    pub fn set_draft_text(&mut self, text: impl Into<String>) {
        self.draft_text = Some(text.into());
    }

    pub fn set_draft_start_ms(&mut self, start_ms: i64) {
        self.draft_start_ms = Some(start_ms);
    }

    pub fn set_draft_end_ms(&mut self, end_ms: i64) {
        self.draft_end_ms = Some(end_ms);
    }

    pub fn discard_draft(&mut self) {
        self.draft_text = None;
        self.draft_start_ms = None;
        self.draft_end_ms = None;
    }

    pub fn has_draft(&self) -> bool {
        self.draft_text.is_some() || self.draft_start_ms.is_some() || self.draft_end_ms.is_some()
    }

    pub fn video_text(&self) -> String {
        let raw = if !self.disable_live_editing
            && let Some(draft) = self.draft_text.as_deref()
        {
            draft
        } else if let Some(line) = self.committed.as_ref() {
            if self.translation_mode {
                line.translation.as_deref().unwrap_or(line.text.as_str())
            } else {
                line.text.as_str()
            }
        } else {
            ""
        };
        fullscreen_line_input(raw).to_owned()
    }

    pub fn strip_display_text(&self) -> String {
        fullscreen_line_text(&self.video_text())
    }

    pub fn video_times(&self) -> String {
        let Some(line) = self.committed.as_ref() else {
            return String::new();
        };
        let start = if !self.disable_live_editing {
            self.draft_start_ms.unwrap_or(line.start_ms)
        } else {
            line.start_ms
        };
        let end = if !self.disable_live_editing {
            self.draft_end_ms.unwrap_or(line.end_ms)
        } else {
            line.end_ms
        };
        format!(
            "{} \u{2013} {}",
            fullscreen_timecode(start),
            fullscreen_timecode(end)
        )
    }

    pub fn active_line_number(&self) -> Option<usize> {
        self.committed.as_ref().map(|l| l.number)
    }
}

#[derive(Clone, Debug)]
struct LineSnapshot {
    index: usize,
    text: String,
    style: String,
}

/// Interactive line editor, undo/redo stack, and style picker hosted in Fullscreen Typesetting.
#[derive(Clone, Debug, Default)]
pub struct FullscreenLineBoxState {
    lines: Vec<FullscreenSubtitleLine>,
    styles: Vec<String>,
    active_index: Option<usize>,
    draft: Option<String>,
    undo_stack: Vec<LineSnapshot>,
    redo_stack: Vec<LineSnapshot>,
    style_picker_open: bool,
    style_filter: String,
    style_selected: usize,
    batch_indices: Vec<usize>,
    step_mode: bool,
}

impl FullscreenLineBoxState {
    pub fn load(&mut self, lines: Vec<FullscreenSubtitleLine>, styles: Vec<String>) {
        self.lines = lines;
        self.styles = styles;
        self.active_index = (!self.lines.is_empty()).then_some(0);
        self.draft = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.batch_indices.clear();
    }

    pub fn lines(&self) -> &[FullscreenSubtitleLine] {
        &self.lines
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    pub fn active_line(&self) -> Option<&FullscreenSubtitleLine> {
        self.active_index.and_then(|i| self.lines.get(i))
    }

    pub fn select_by_id(&mut self, id: u64) -> bool {
        let Some(pos) = self.lines.iter().position(|l| l.id == id) else {
            return false;
        };
        self.active_index = Some(pos);
        self.draft = None;
        true
    }

    pub fn clear_selection(&mut self) {
        self.active_index = None;
        self.draft = None;
    }

    pub fn set_actor_on_active(&mut self, actor: impl Into<String>) {
        if let Some(i) = self.active_index
            && let Some(line) = self.lines.get_mut(i)
        {
            line.actor = actor.into();
        }
    }

    pub fn visible_line_id_at(&self, pts_ms: i64) -> Option<u64> {
        self.lines
            .iter()
            .find(|l| pts_ms >= l.start_ms && pts_ms < l.end_ms)
            .map(|l| l.id)
    }

    pub fn field_text(&self) -> String {
        if let Some(draft) = self.draft.as_deref() {
            return fullscreen_one_row(draft);
        }
        self.active_line()
            .map(|l| fullscreen_one_row(&l.text))
            .unwrap_or_default()
    }

    pub fn has_draft(&self) -> bool {
        self.draft.is_some()
    }

    pub fn edit_text(&mut self, text: impl Into<String>) {
        self.draft = Some(fullscreen_one_row(&text.into()));
    }

    pub fn append_text(&mut self, suffix: &str) {
        let mut current = self.field_text();
        current.push_str(suffix);
        self.draft = Some(fullscreen_one_row(&current));
    }

    pub fn commit_draft(&mut self) -> bool {
        let Some(draft) = self.draft.take() else {
            return false;
        };
        let Some(idx) = self.active_index else {
            return false;
        };
        let Some(line) = self.lines.get_mut(idx) else {
            return false;
        };
        if line.text == draft {
            return false;
        }
        self.undo_stack.push(LineSnapshot {
            index: idx,
            text: line.text.clone(),
            style: line.style.clone(),
        });
        self.redo_stack.clear();
        line.text = draft;
        true
    }

    pub fn revert_draft(&mut self) -> bool {
        self.draft.take().is_some()
    }

    pub fn step_line(&mut self, delta: isize) -> bool {
        let Some(idx) = self.active_index else {
            return false;
        };
        let next = idx as isize + delta;
        if next < 0 || (next as usize) >= self.lines.len() {
            return false;
        }
        self.draft = None;
        self.active_index = Some(next as usize);
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let Some(line) = self.lines.get_mut(prev.index) else {
            return false;
        };
        self.redo_stack.push(LineSnapshot {
            index: prev.index,
            text: line.text.clone(),
            style: line.style.clone(),
        });
        line.text = prev.text;
        line.style = prev.style;
        self.active_index = Some(prev.index);
        self.draft = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let Some(line) = self.lines.get_mut(next.index) else {
            return false;
        };
        self.undo_stack.push(LineSnapshot {
            index: next.index,
            text: line.text.clone(),
            style: line.style.clone(),
        });
        line.text = next.text;
        line.style = next.style;
        self.active_index = Some(next.index);
        self.draft = None;
        true
    }

    pub fn open_style_picker(&mut self) {
        self.style_picker_open = true;
        self.style_filter.clear();
        self.style_selected = 0;
    }

    pub fn close_style_picker(&mut self) {
        self.style_picker_open = false;
    }

    pub fn is_style_picker_open(&self) -> bool {
        self.style_picker_open
    }

    pub fn set_style_filter(&mut self, filter: impl Into<String>) {
        self.style_filter = filter.into();
        self.style_selected = 0;
    }

    pub fn filtered_styles(&self) -> Vec<&str> {
        let needle = self.style_filter.to_ascii_lowercase();
        self.styles
            .iter()
            .map(String::as_str)
            .filter(|s| needle.is_empty() || s.to_ascii_lowercase().contains(&needle))
            .collect()
    }

    pub fn move_style_selection(&mut self, delta: isize) {
        let count = self.filtered_styles().len();
        if count == 0 {
            self.style_selected = 0;
            return;
        }
        let next = (self.style_selected as isize + delta).clamp(0, (count - 1) as isize);
        self.style_selected = next as usize;
    }

    pub fn apply_selected_style(&mut self) -> Option<String> {
        let chosen = self
            .filtered_styles()
            .get(self.style_selected)
            .copied()?
            .to_owned();
        if self.apply_style(&chosen) {
            self.style_picker_open = false;
            Some(chosen)
        } else {
            None
        }
    }

    pub fn apply_style(&mut self, style: &str) -> bool {
        let Some(idx) = self.active_index else {
            return false;
        };
        let Some(line) = self.lines.get_mut(idx) else {
            return false;
        };
        if line.style != style {
            self.undo_stack.push(LineSnapshot {
                index: idx,
                text: line.text.clone(),
                style: line.style.clone(),
            });
            self.redo_stack.clear();
            line.style = style.to_owned();
        }
        if self.step_mode && idx + 1 < self.lines.len() {
            self.active_index = Some(idx + 1);
            self.draft = None;
        }
        true
    }

    pub fn set_batch(&mut self, indices: Vec<usize>) {
        self.batch_indices = indices
            .into_iter()
            .filter(|&i| i < self.lines.len())
            .collect();
        self.batch_indices.sort_unstable();
        self.batch_indices.dedup();
    }

    pub fn clear_batch(&mut self) {
        self.batch_indices.clear();
    }

    pub fn batch_count(&self) -> usize {
        self.batch_indices.len()
    }

    pub fn set_step_mode(&mut self, on: bool) {
        self.step_mode = on;
    }

    pub fn is_step_mode(&self) -> bool {
        self.step_mode
    }

    pub fn style_step(&self, delta: isize) -> Option<(usize, u64, usize)> {
        let idx = self.active_index?;
        let target_idx = if !self.batch_indices.is_empty() {
            let pos = self.batch_indices.iter().position(|&i| i == idx)?;
            let next = pos as isize + delta;
            if next < 0 || (next as usize) >= self.batch_indices.len() {
                return None;
            }
            self.batch_indices[next as usize]
        } else {
            let next = idx as isize + delta;
            if next < 0 || (next as usize) >= self.lines.len() {
                return None;
            }
            next as usize
        };
        let from_number = self.lines[idx].number;
        let to = &self.lines[target_idx];
        Some((from_number, to.id, to.number))
    }

    pub fn step_foot_text(&self, chosen_style: &str) -> Option<String> {
        if !self.step_mode {
            return None;
        }
        let line = self.active_line()?;
        let next_num = self
            .active_index
            .and_then(|i| self.lines.get(i + 1))
            .map(|l| l.number)
            .unwrap_or(line.number);
        Some(format!(
            "Enter applies \u{201C}{chosen_style}\u{201D} to line {} and goes to {next_num}.",
            line.number
        ))
    }
}

/// One-shot `video.fullScreenOnStart` arming guard ensuring a cancelled dirty-close prompt does
/// not enter fullscreen on a later plain `open_video`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FullscreenOnStartGuard {
    armed: bool,
    pending_review: bool,
}

impl FullscreenOnStartGuard {
    /// Starts an `openSingleVideo` / `openStartVideo` flow. Returns `true` if a dirty-close review
    /// dialog must be shown before opening.
    pub fn begin_open(&mut self, full_screen_on_start: bool, subtitles_dirty: bool) -> bool {
        self.armed = full_screen_on_start;
        if subtitles_dirty {
            self.pending_review = true;
            true
        } else {
            self.pending_review = false;
            false
        }
    }

    pub fn is_review_pending(&self) -> bool {
        self.pending_review
    }

    /// Cancels the dirty-close review and disarms the one-shot fullscreen-on-start flag.
    pub fn cancel_review(&mut self) {
        self.pending_review = false;
        self.armed = false;
    }

    /// Discards dirty changes and allows the armed open to proceed.
    pub fn discard_review(&mut self) {
        self.pending_review = false;
    }

    /// Consumes the one-shot flag when the opened video becomes ready.
    pub fn take_should_enter_fullscreen(&mut self) -> bool {
        if self.pending_review {
            return false;
        }
        let enter = self.armed;
        self.armed = false;
        enter
    }
}

/// Snapshot of one fullscreen enter/leave transition (mirrors `video_fullscreen_workflow` telemetry).
#[derive(Clone, Debug, PartialEq)]
pub struct FullscreenTransition {
    pub active: bool,
    pub monitor: i32,
    pub screen_name: String,
    pub scale_factor: f64,
    pub fullscreen_geometry: MonitorRect,
    pub screen_geometry: MonitorRect,
    pub main_geometry: MonitorRect,
    pub presenter_in_fullscreen: bool,
    pub video_dock_open: bool,
    pub focus_in_fullscreen: bool,
    pub focus_item: String,
}

/// L3 GPUI Fullscreen Video view & controller reusing L0 [`hikari_video::fullscreen`] helpers and
/// hosting [`VideoStageElement`] + bar auto-hide + Typesetting line box + volume/strip controls.
pub struct VideoFullscreenView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    video_panel: Entity<VideoPanelView>,
    stage: Rc<RefCell<StageShared>>,
    active: bool,
    mode: FullscreenMode,
    monitors: Vec<FullscreenMonitorInfo>,
    main_geometry: MonitorRect,
    active_monitor: i32,
    platform_name: String,
    bar_mode: FullscreenBarMode,
    bar_position: FullscreenBarPosition,
    hide_pointer: bool,
    overlays_enabled: bool,
    progress_bar_enabled: bool,
    opens_in: FullscreenMode,
    set_visible_line_after_fs: bool,
    pause_on_click: bool,
    awake: bool,
    idle_interval: Duration,
    last_activity: Instant,
    last_pointer: Option<Point2D>,
    pointer_over_bar: bool,
    context_menu_open: bool,
    strip_menu_open: bool,
    audio_menu_open: bool,
    hint_visible: bool,
    seeking: bool,
    failed_frame: Option<i64>,
    focus_target: FullscreenFocusTarget,
    muted: bool,
    recorded_gains: Vec<f64>,
    audio_devices: Vec<String>,
    active_audio_device: usize,
    pending_frame_generation: Option<(i64, u64)>,
    rendered_frame_generation: Option<(i64, u64)>,
    line_presentation: VideoLinePresentation,
    line_box: FullscreenLineBoxState,
    on_start: FullscreenOnStartGuard,
    toasts: Vec<FullscreenToast>,
    host_actions: Vec<FullscreenHostAction>,
    transitions: Vec<FullscreenTransition>,
    recent_subtitles: Vec<String>,
    recent_videos: Vec<String>,
    filters: Vec<VideoFilterEntry>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for VideoFullscreenView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VideoFullscreenView {
    pub fn new(
        i18n: Entity<I18nEntity>,
        video_panel: Entity<VideoPanelView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&i18n, |_this, _i18n, _event: &LocaleChanged, cx| {
                cx.notify();
            }),
        );

        let mut this = Self {
            focus_handle: cx.focus_handle(),
            i18n,
            video_panel,
            stage: Rc::new(RefCell::new(StageShared::default())),
            active: false,
            mode: FullscreenMode::Simple,
            monitors: vec![FullscreenMonitorInfo::new(
                "Monitor-1",
                MonitorRect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                1.0,
            )],
            main_geometry: MonitorRect {
                x: 100,
                y: 80,
                width: 1280,
                height: 800,
            },
            active_monitor: -1,
            platform_name: String::from("xcb"),
            bar_mode: FullscreenBarMode::Auto,
            bar_position: FullscreenBarPosition::Below,
            hide_pointer: true,
            overlays_enabled: true,
            progress_bar_enabled: true,
            opens_in: FullscreenMode::Simple,
            set_visible_line_after_fs: false,
            pause_on_click: false,
            awake: true,
            idle_interval: Duration::from_secs(2),
            last_activity: Instant::now(),
            last_pointer: None,
            pointer_over_bar: false,
            context_menu_open: false,
            strip_menu_open: false,
            audio_menu_open: false,
            hint_visible: false,
            seeking: false,
            failed_frame: None,
            focus_target: FullscreenFocusTarget::Keys,
            muted: false,
            recorded_gains: Vec::new(),
            audio_devices: vec![String::from("Default")],
            active_audio_device: 0,
            pending_frame_generation: None,
            rendered_frame_generation: None,
            line_presentation: VideoLinePresentation::default(),
            line_box: FullscreenLineBoxState::default(),
            on_start: FullscreenOnStartGuard::default(),
            toasts: Vec::new(),
            host_actions: Vec::new(),
            transitions: Vec::new(),
            recent_subtitles: Vec::new(),
            recent_videos: Vec::new(),
            filters: Vec::new(),
            _subscriptions: Vec::new(),
        };

        if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            this.sync_from_settings(settings_handle.read(cx));
            subscriptions.push(cx.subscribe(
                &settings_handle,
                |this, entity, _event: &SettingsChanged, cx| {
                    this.sync_from_settings(entity.read(cx));
                    cx.notify();
                },
            ));
        }

        let entity = cx.entity();
        let entity_id = entity.entity_id();
        if active_video_fullscreen(cx).is_none() {
            set_active_video_fullscreen(&entity, cx);
        }
        cx.on_release(move |this, cx| {
            this.active = false;
            clear_active_video_fullscreen(entity_id, cx);
        })
        .detach();

        this._subscriptions = subscriptions;
        this
    }

    fn sync_from_settings(&mut self, settings: &hikari_shell::SettingsEntity) {
        let win = WindowId(0);
        self.bar_mode = fullscreen_bar_mode(settings.integer(ids::VIDEO_FULLSCREEN_BAR, win));
        self.bar_position =
            fullscreen_bar_position(settings.integer(ids::VIDEO_FULLSCREEN_BAR_POSITION, win));
        self.hide_pointer = settings.boolean(ids::VIDEO_FULLSCREEN_HIDE_POINTER, win);
        self.overlays_enabled = settings.boolean(ids::VIDEO_FULLSCREEN_OVERLAYS, win);
        self.progress_bar_enabled = settings.boolean(ids::VIDEO_PROGRESS_BAR, win);
        self.opens_in = fullscreen_mode(settings.integer(ids::VIDEO_FULLSCREEN_OPENS_IN, win));
        self.set_visible_line_after_fs =
            settings.boolean(ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN, win);
        self.pause_on_click = settings.boolean(ids::VIDEO_PAUSE_ON_CLICK, win);
        self.line_presentation.disable_live_editing =
            settings.boolean(ids::VIDEO_DISABLE_LIVE_EDITING, win);
    }

    fn setting_bool(&self, id: &str, fallback: bool, cx: &App) -> bool {
        cx.try_global::<SettingsHandle>()
            .map_or(fallback, |h| h.0.read(cx).boolean(id, WindowId(0)))
    }

    fn setting_int(&self, id: &str, fallback: i64, cx: &App) -> i64 {
        cx.try_global::<SettingsHandle>()
            .map_or(fallback, |h| h.0.read(cx).integer(id, WindowId(0)))
    }

    fn persist_setting(&self, id: &str, value: SettingValue, cx: &mut App) {
        if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            handle.update(cx, |s, cx| {
                let _ = s.set(id, value, cx);
            });
        }
    }

    pub fn set_monitors(
        &mut self,
        monitors: Vec<FullscreenMonitorInfo>,
        main_geometry: MonitorRect,
        cx: &mut Context<Self>,
    ) {
        if !monitors.is_empty() {
            self.monitors = monitors;
        }
        self.main_geometry = main_geometry;
        let count = self.monitors.len();
        self.video_panel
            .update(cx, |v, cx| v.set_monitor_count(count, cx));
        cx.notify();
    }

    pub fn monitors(&self) -> &[FullscreenMonitorInfo] {
        &self.monitors
    }

    pub fn set_platform_name(&mut self, platform: impl Into<String>) {
        self.platform_name = platform.into();
    }

    pub fn owned_by_main_window(&self) -> bool {
        fullscreen_owned_by_main_window(&self.platform_name)
    }

    pub fn set_idle_interval(&mut self, interval: Duration) {
        self.idle_interval = interval;
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn mode(&self) -> FullscreenMode {
        self.mode
    }

    pub fn monitor(&self) -> i32 {
        self.active_monitor
    }

    pub fn active_monitor_info(&self) -> Option<&FullscreenMonitorInfo> {
        usize::try_from(self.active_monitor)
            .ok()
            .and_then(|idx| self.monitors.get(idx))
    }

    pub fn on_another_monitor(&self) -> bool {
        if !self.active || self.active_monitor < 0 {
            return false;
        }
        let rects: Vec<MonitorRect> = self.monitors.iter().map(|m| m.rect).collect();
        let main_monitor = fullscreen_monitor(0, &rects, self.main_geometry);
        self.active_monitor != main_monitor
    }

    pub fn video_dock_open(&self) -> bool {
        !self.on_another_monitor()
    }

    pub fn bar_mode(&self) -> FullscreenBarMode {
        self.bar_mode
    }

    pub fn bar_position(&self) -> FullscreenBarPosition {
        self.bar_position
    }

    pub fn strip_reserved(&self) -> bool {
        fullscreen_strip_reserved(self.bar_position, self.bar_mode)
    }

    pub fn strip_height(&self) -> f32 {
        match self.bar_position {
            FullscreenBarPosition::Below => FULLSCREEN_STRIP_BELOW_HEIGHT,
            FullscreenBarPosition::Over => FULLSCREEN_STRIP_OVER_HEIGHT,
        }
    }

    pub fn presenter_bounds(&self) -> (f32, f32) {
        let rect = self
            .active_monitor_info()
            .map(|m| m.rect)
            .unwrap_or(self.main_geometry);
        let width = rect.width.max(1) as f32;
        let full_h = rect.height.max(1) as f32;
        let height = if self.strip_reserved() {
            (full_h - self.strip_height()).max(1.0)
        } else {
            full_h
        };
        (width, height)
    }

    pub fn bar_state(&self, cx: &App) -> FullscreenBarState {
        FullscreenBarState {
            awake: self.awake || self.video_panel.read(cx).jump_to_state().is_visible(),
            playing: self.video_panel.read(cx).is_playing(),
            menu_open: self.menu_open(),
            pointer_over_bar: self.pointer_over_bar,
        }
    }

    pub fn menu_open(&self) -> bool {
        self.context_menu_open || self.strip_menu_open || self.audio_menu_open
    }

    pub fn is_bar_shown(&self, cx: &App) -> bool {
        if self.mode == FullscreenMode::Typesetting {
            return false;
        }
        fullscreen_bar_shown(self.bar_mode, self.bar_state(cx))
    }

    pub fn is_pointer_hidden(&self, cx: &App) -> bool {
        if !self.active || self.mode == FullscreenMode::Typesetting {
            return false;
        }
        fullscreen_pointer_hidden(self.hide_pointer, self.bar_state(cx))
    }

    pub fn is_idle(&self, cx: &App) -> bool {
        fullscreen_idle(self.bar_state(cx))
    }

    pub fn is_hint_visible(&self) -> bool {
        self.active && self.hint_visible
    }

    pub fn hint_text(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("video-press-esc-to-exit-full")
            .into_owned()
    }

    pub fn is_seeking(&self) -> bool {
        self.seeking
    }

    pub fn set_seeking(&mut self, seeking: bool, cx: &mut Context<Self>) {
        self.seeking = seeking;
        cx.notify();
    }

    pub fn failed_frame(&self) -> Option<i64> {
        self.failed_frame
    }

    pub fn set_failed_frame(&mut self, frame: Option<i64>, cx: &mut Context<Self>) {
        self.failed_frame = frame;
        cx.notify();
    }

    pub fn failure_message(&self, cx: &App) -> Option<String> {
        let frame = self.failed_frame?;
        let name = self.video_name(cx);
        let mut args = FluentArgs::new();
        args.set("arg1", frame.to_string());
        args.set("arg2", name);
        let mut out = String::new();
        if !self
            .i18n
            .read(cx)
            .format_into("video-can-t-decode-frame-of", &args, &mut out)
        {
            out = self
                .i18n
                .read(cx)
                .get("video-seek-to-another-time-or")
                .into_owned();
        }
        Some(out)
    }

    pub fn is_progress_bar_visible(&self, cx: &App) -> bool {
        self.active
            && self.setting_bool(ids::VIDEO_FULLSCREEN_OVERLAYS, self.overlays_enabled, cx)
            && self.setting_bool(ids::VIDEO_PROGRESS_BAR, self.progress_bar_enabled, cx)
    }

    pub fn progress_text(&self, cx: &App) -> String {
        let pos_ms = self.position_ms(cx);
        let dur_ms = self.duration_ms(cx);
        fullscreen_progress_text(pos_ms, dur_ms)
    }

    pub fn progress_bar_layout(&self, client_width: i32, cx: &App) -> FullscreenProgressBar {
        fullscreen_progress_bar(
            client_width,
            140,
            18,
            self.position_ms(cx),
            self.duration_ms(cx),
        )
    }

    pub fn position_ms(&self, cx: &App) -> i64 {
        let panel = self.video_panel.read(cx);
        let meta = self.active_meta(cx);
        if let Some(m) = meta
            && m.fps.is_finite()
            && m.fps > 0.0
        {
            return ((panel.current_frame() as f64) * 1_000.0 / m.fps).round() as i64;
        }
        0
    }

    pub fn duration_ms(&self, cx: &App) -> i64 {
        let Some(meta) = self.active_meta(cx) else {
            return 0;
        };
        if meta.fps.is_finite() && meta.fps > 0.0 && meta.frame_count > 0 {
            ((meta.frame_count as f64) * 1_000.0 / meta.fps).round() as i64
        } else {
            0
        }
    }

    pub fn position_text(&self, cx: &App) -> String {
        fullscreen_timecode(self.position_ms(cx))
    }

    pub fn length_text(&self, cx: &App) -> String {
        fullscreen_timecode(self.duration_ms(cx))
    }

    pub fn video_name(&self, cx: &App) -> String {
        let label = self
            .active_meta(cx)
            .map(|m| m.path_label)
            .unwrap_or_default();
        label
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(label.as_str())
            .to_owned()
    }

    pub fn focus_target(&self) -> FullscreenFocusTarget {
        self.focus_target
    }

    pub fn line_presentation(&self) -> &VideoLinePresentation {
        &self.line_presentation
    }

    pub fn line_presentation_mut(&mut self) -> &mut VideoLinePresentation {
        &mut self.line_presentation
    }

    pub fn line_box(&self) -> &FullscreenLineBoxState {
        &self.line_box
    }

    pub fn line_box_mut(&mut self) -> &mut FullscreenLineBoxState {
        &mut self.line_box
    }

    pub fn on_start_guard(&self) -> &FullscreenOnStartGuard {
        &self.on_start
    }

    pub fn on_start_guard_mut(&mut self) -> &mut FullscreenOnStartGuard {
        &mut self.on_start
    }

    pub fn transitions(&self) -> &[FullscreenTransition] {
        &self.transitions
    }

    pub fn take_host_actions(&mut self) -> Vec<FullscreenHostAction> {
        std::mem::take(&mut self.host_actions)
    }

    pub fn host_actions(&self) -> &[FullscreenHostAction] {
        &self.host_actions
    }

    pub fn toasts(&self) -> &[FullscreenToast] {
        &self.toasts
    }

    pub fn push_toast(&mut self, toast: FullscreenToast, cx: &mut Context<Self>) {
        self.toasts.push(toast);
        cx.notify();
    }

    pub fn activate_toast_details(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if index >= self.toasts.len() {
            return false;
        }
        self.toasts.remove(index);
        let _ = self.leave(cx);
        self.host_actions.push(FullscreenHostAction::OpenLog);
        cx.notify();
        true
    }

    pub fn set_recent_files(
        &mut self,
        subtitles: Vec<String>,
        videos: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.recent_subtitles = subtitles.clone();
        self.recent_videos = videos.clone();
        self.video_panel
            .update(cx, |v, cx| v.set_recent_files(subtitles, videos, cx));
        cx.notify();
    }

    pub fn set_filters(&mut self, filters: Vec<VideoFilterEntry>, cx: &mut Context<Self>) {
        self.filters = filters.clone();
        self.video_panel
            .update(cx, |v, cx| v.set_filters(filters, cx));
        cx.notify();
    }

    pub fn paint_stats(&self) -> StagePaintStats {
        self.stage.borrow().stats.clone()
    }

    pub fn viewport(&self) -> VideoViewport {
        self.stage.borrow().viewport
    }

    /// Notes that a decoded frame is pending presentation before moving surfaces into fullscreen.
    pub fn mark_pending_frame(&mut self, frame_index: i64, generation: u64) {
        self.pending_frame_generation = Some((frame_index, generation));
    }

    pub fn rendered_frame(&self) -> Option<(i64, u64)> {
        self.rendered_frame_generation
    }

    fn active_source(&self, cx: &App) -> Option<Arc<dyn VideoFrameSource>> {
        self.video_panel.read(cx).frame_source(cx).or_else(|| {
            cx.try_global::<VideoFrameSourceHandle>()
                .map(|h| Arc::clone(&h.0))
        })
    }

    fn active_meta(&self, cx: &App) -> Option<VideoSourceMeta> {
        self.active_source(cx).and_then(|s| s.metadata())
    }

    fn record_transition(&mut self, cx: &App) {
        let info = self
            .active_monitor_info()
            .cloned()
            .unwrap_or_else(|| FullscreenMonitorInfo::new("Monitor-1", self.main_geometry, 1.0));
        self.transitions.push(FullscreenTransition {
            active: self.active,
            monitor: self.active_monitor,
            screen_name: info.name,
            scale_factor: info.scale_factor,
            fullscreen_geometry: info.rect,
            screen_geometry: info.rect,
            main_geometry: self.main_geometry,
            presenter_in_fullscreen: self.active,
            video_dock_open: self.video_dock_open(),
            focus_in_fullscreen: self.active,
            focus_item: if self.active {
                String::from("videoFullscreenKeys")
            } else {
                String::from("videoPanel")
            },
        });
        let _ = cx;
    }

    fn enter_on_monitor(
        &mut self,
        requested_monitor: i32,
        mode: FullscreenMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_meta(cx).is_none() {
            return false;
        }
        let rects: Vec<MonitorRect> = self.monitors.iter().map(|m| m.rect).collect();
        let chosen = fullscreen_monitor(requested_monitor, &rects, self.main_geometry);
        if chosen < 0 {
            return false;
        }
        self.active = true;
        self.mode = mode;
        self.active_monitor = chosen;
        self.awake = true;
        self.last_activity = Instant::now();
        self.hint_visible = true;
        self.focus_target = FullscreenFocusTarget::Keys;
        self.video_panel
            .update(cx, |v, cx| v.set_fullscreen_state(true, cx));
        if let Some(pending) = self.pending_frame_generation {
            self.rendered_frame_generation = Some(pending);
        } else if let Some(source) = self.active_source(cx)
            && let Some(vf) = source.current_video_frame()
        {
            let frame_idx = self.video_panel.read(cx).current_frame();
            self.rendered_frame_generation = Some((frame_idx, vf.generation));
        }
        self.record_transition(cx);
        cx.notify();
        true
    }

    /// Toggles fullscreen on `monitor` (`0` = monitor containing main window, `1..` = explicit).
    pub fn toggle(&mut self, monitor: i32, cx: &mut Context<Self>) -> bool {
        if self.active {
            if monitor > 0 && monitor != self.active_monitor {
                return self.enter_on_monitor(monitor, self.mode, cx);
            }
            return self.leave(cx);
        }
        let opens_in = fullscreen_mode(self.setting_int(
            ids::VIDEO_FULLSCREEN_OPENS_IN,
            self.opens_in as i64,
            cx,
        ));
        self.enter_on_monitor(monitor, opens_in, cx)
    }

    /// Enters or toggles Fullscreen Typesetting mode (`GLOBAL_FULL_SCREEN_TYPESETTING`).
    pub fn toggle_typesetting(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active && self.mode == FullscreenMode::Typesetting {
            return self.leave(cx);
        }
        if self.active {
            self.set_mode(FullscreenMode::Typesetting, cx);
            return true;
        }
        self.enter_on_monitor(0, FullscreenMode::Typesetting, cx)
    }

    /// Switches between `Simple` and `Typesetting` in place without leaving fullscreen or seeking.
    pub fn set_mode(&mut self, mode: FullscreenMode, cx: &mut Context<Self>) {
        self.mode = mode;
        if mode == FullscreenMode::Simple {
            self.awake = true;
            self.last_activity = Instant::now();
        }
        cx.notify();
    }

    /// Leaves fullscreen, returning presentation and keyboard focus to the docked Video panel.
    pub fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        self.hint_visible = false;
        self.context_menu_open = false;
        self.strip_menu_open = false;
        self.audio_menu_open = false;
        self.pointer_over_bar = false;
        self.focus_target = FullscreenFocusTarget::Keys;
        self.video_panel
            .update(cx, |v, cx| v.set_fullscreen_state(false, cx));
        self.record_transition(cx);
        cx.notify();
        true
    }

    /// Mirrors host window close request while fullscreen: leaves fullscreen cleanly.
    pub fn handle_window_close_request(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active {
            let _ = self.leave(cx);
            return false;
        }
        true
    }

    /// Called when the video is unloaded: automatically leaves fullscreen if active.
    pub fn on_video_unloaded(&mut self, cx: &mut Context<Self>) {
        if self.active {
            let _ = self.leave(cx);
        }
    }

    /// Called when a video finishes opening through a single-open / start-video flow.
    pub fn on_video_opened(&mut self, cx: &mut Context<Self>) -> bool {
        if self.on_start.take_should_enter_fullscreen() {
            return self.enter_on_monitor(0, self.opens_in, cx);
        }
        false
    }

    pub fn set_bar_mode(&mut self, mode: FullscreenBarMode, cx: &mut Context<Self>) {
        self.bar_mode = mode;
        self.persist_setting(
            ids::VIDEO_FULLSCREEN_BAR,
            SettingValue::Int(mode as i64),
            cx,
        );
        cx.notify();
    }

    pub fn cycle_bar_mode(&mut self, cx: &mut Context<Self>) -> FullscreenBarMode {
        let next = next_fullscreen_bar_mode(self.bar_mode);
        self.set_bar_mode(next, cx);
        next
    }

    pub fn set_bar_position(&mut self, position: FullscreenBarPosition, cx: &mut Context<Self>) {
        self.bar_position = position;
        self.persist_setting(
            ids::VIDEO_FULLSCREEN_BAR_POSITION,
            SettingValue::Int(position as i64),
            cx,
        );
        cx.notify();
    }

    pub fn set_progress_bar_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.progress_bar_enabled = enabled;
        self.persist_setting(ids::VIDEO_PROGRESS_BAR, SettingValue::Bool(enabled), cx);
        cx.notify();
    }

    /// Handles pointer motion over fullscreen; ignores synthetic repeats at the exact same point.
    pub fn on_pointer_move(
        &mut self,
        pos: Point2D,
        over_bar: bool,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pointer_over_bar = over_bar;
        if let Some(prev) = self.last_pointer
            && (prev.x - pos.x).abs() < 0.5
            && (prev.y - pos.y).abs() < 0.5
        {
            return false;
        }
        self.last_pointer = Some(pos);
        self.awake = true;
        self.last_activity = now;
        cx.notify();
        true
    }

    /// Evaluates the idle auto-hide timer at `now`.
    pub fn poll_idle(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        if !self.active || !self.awake {
            return false;
        }
        if now.saturating_duration_since(self.last_activity) >= self.idle_interval {
            let playing = self.video_panel.read(cx).is_playing();
            if playing && !self.menu_open() && !self.pointer_over_bar {
                self.awake = false;
                cx.notify();
                return true;
            }
        }
        false
    }

    pub fn note_playback_changed(&mut self, playing: bool, now: Instant, cx: &mut Context<Self>) {
        if !playing {
            self.awake = true;
        }
        self.last_activity = now;
        cx.notify();
    }

    pub fn open_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu_open = true;
        self.awake = true;
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu_open = false;
        cx.notify();
    }

    pub fn open_strip_menu(&mut self, cx: &mut Context<Self>) {
        self.strip_menu_open = true;
        self.awake = true;
        cx.notify();
    }

    pub fn close_strip_menu(&mut self, cx: &mut Context<Self>) {
        self.strip_menu_open = false;
        cx.notify();
    }

    pub fn open_audio_menu(&mut self, cx: &mut Context<Self>) {
        self.audio_menu_open = true;
        self.awake = true;
        cx.notify();
    }

    pub fn close_audio_menu(&mut self, cx: &mut Context<Self>) {
        self.audio_menu_open = false;
        cx.notify();
    }

    pub fn audio_menu_model(&self) -> FullscreenAudioMenuModel {
        FullscreenAudioMenuModel {
            opened: self.audio_menu_open,
            devices: self.audio_devices.clone(),
            active_device: self.active_audio_device,
            has_volume_slider: false,
            has_linked_volume_toggle: false,
        }
    }

    pub fn trigger_audio_settings(&mut self, cx: &mut Context<Self>) {
        self.audio_menu_open = false;
        let _ = self.leave(cx);
        self.host_actions.push(FullscreenHostAction::OpenSettings);
        cx.notify();
    }

    pub fn trigger_fullscreen_settings(&mut self, cx: &mut Context<Self>) {
        self.strip_menu_open = false;
        let _ = self.leave(cx);
        self.host_actions
            .push(FullscreenHostAction::OpenFullscreenSettings);
        cx.notify();
    }

    /// Triggers "Open editor" from the fullscreen context menu: leaves fullscreen, selects the
    /// visible subtitle line at the current timestamp, and asks the host to open/focus the editor.
    pub fn trigger_open_editor(&mut self, cx: &mut Context<Self>) {
        self.context_menu_open = false;
        let pts_ms = self.position_ms(cx);
        let _ = self.leave(cx);
        if let Some(id) = self.line_box.visible_line_id_at(pts_ms) {
            self.line_box.select_by_id(id);
        }
        self.host_actions.push(FullscreenHostAction::OpenEditor {
            select_visible_line: true,
        });
        cx.notify();
    }

    /// Builds the fullscreen right-click context menu model with live monitor & bar-mode checks.
    pub fn context_menu_model(&self, cx: &App) -> VideoContextMenuModel {
        let default_km = Keymap::with_defaults();
        let km_ref = if let Some(handle) = cx.try_global::<KeymapHandle>() {
            handle.0.read(cx).keymap()
        } else {
            &default_km
        };
        let panel = self.video_panel.read(cx);
        build_video_context_menu(VideoContextMenuInputs {
            opened: self.context_menu_open,
            has_video: self.active_meta(cx).is_some(),
            is_playing: panel.is_playing(),
            is_zoomed: panel.is_zoomed_or_panned(),
            is_fullscreen: self.active,
            render_cost_visible: panel.render_cost_overlay().is_visible(),
            monitor_count: self.monitors.len(),
            active_monitor: self.active_monitor,
            fullscreen_bar_mode: self.bar_mode,
            progress_bar_visible: self.progress_bar_enabled,
            recent_subtitles: &self.recent_subtitles,
            recent_videos: &self.recent_videos,
            filters: &self.filters,
            keymap: km_ref,
            i18n: self.i18n.read(cx).runtime(),
        })
    }

    /// Builds the strip right-click menu (`Bar position`, `Show bar`, `Full-screen settings…`).
    pub fn strip_menu_model(&self, cx: &App) -> FullscreenStripMenuModel {
        let i18n = self.i18n.read(cx);
        FullscreenStripMenuModel {
            opened: self.strip_menu_open,
            position_title: i18n.get("video-bar-position").into_owned(),
            show_title: i18n.get("video-show-bar").into_owned(),
            settings_text: i18n.get("video-full-screen-settings").into_owned(),
            position_below_checked: self.bar_position == FullscreenBarPosition::Below,
            position_over_checked: self.bar_position == FullscreenBarPosition::Over,
            mode_auto_text: i18n.get("video-auto-hide").into_owned(),
            mode_always_text: i18n.get("video-always").into_owned(),
            mode_never_text: i18n.get("video-never").into_owned(),
            mode_auto_checked: self.bar_mode == FullscreenBarMode::Auto,
            mode_always_checked: self.bar_mode == FullscreenBarMode::Always,
            mode_never_checked: self.bar_mode == FullscreenBarMode::Never,
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn volume_steps(&self, cx: &App) -> i32 {
        self.video_panel.read(cx).volume_steps()
    }

    pub fn slider_volume_value(&self, cx: &App) -> i32 {
        if self.muted {
            VIDEO_VOLUME_MIN_STEP
        } else {
            self.video_panel.read(cx).volume_steps()
        }
    }

    pub fn effective_gain(&self, cx: &App) -> f64 {
        if self.muted {
            0.0
        } else {
            video_volume_gain(self.video_panel.read(cx).volume_steps())
        }
    }

    pub fn recorded_gains(&self) -> &[f64] {
        &self.recorded_gains
    }

    pub fn clear_recorded_gains(&mut self) {
        self.recorded_gains.clear();
    }

    /// Sets volume steps (`-86..=0`); if muted, unmutes directly to the target gain without
    /// transiently restoring the previous louder level.
    pub fn set_volume_steps(&mut self, steps: i32, cx: &mut Context<Self>) {
        let clamped = steps.clamp(VIDEO_VOLUME_MIN_STEP, 0);
        self.muted = false;
        let gain = video_volume_gain(clamped);
        self.recorded_gains.push(gain);
        self.video_panel.update(cx, |v, cx| {
            v.set_volume_steps(clamped, cx);
        });
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        let gain = self.effective_gain(cx);
        self.recorded_gains.push(gain);
        self.video_panel.update(cx, |v, cx| {
            v.set_volume(gain as f32, cx);
        });
        cx.notify();
    }

    /// Handles a mouse wheel notch over the speaker icon or Ctrl+wheel over the strip.
    pub fn wheel_volume(&mut self, notches: i32, cx: &mut Context<Self>) -> bool {
        let current = self.video_panel.read(cx).volume_steps();
        let Some(next) = video_volume_wheel_step(current, notches) else {
            return false;
        };
        self.set_volume_steps(next, cx);
        true
    }

    pub fn speaker_icon_role(&self) -> &'static str {
        if self.muted { "volume-muted" } else { "volume" }
    }

    pub fn speaker_accessible_name(&self, cx: &App) -> String {
        let key = if self.muted {
            "video-unmute"
        } else {
            "video-mute"
        };
        self.i18n.read(cx).get(key).into_owned()
    }

    pub fn speaker_tooltip(&self, cx: &App) -> String {
        let action = self.speaker_accessible_name(cx);
        let mut args = FluentArgs::new();
        args.set("arg1", action);
        let mut out = String::new();
        if self
            .i18n
            .read(cx)
            .format_into("video-wheel-volume-right-click-output", &args, &mut out)
        {
            out
        } else {
            self.speaker_accessible_name(cx)
        }
    }

    pub fn typeset_button_label(&self, cx: &App) -> String {
        self.i18n.read(cx).get("video-typeset").into_owned()
    }

    pub fn typeset_button_tooltip(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("video-typeset-switch-to-full-screen")
            .into_owned()
    }

    pub fn simple_button_tooltip(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("video-simple-switch-to-full-screen")
            .into_owned()
    }

    pub fn leading_line_accessible_name(&self, cx: &App) -> String {
        if let Some(num) = self.line_presentation.active_line_number() {
            let text = self.line_presentation.strip_display_text();
            let mut args = FluentArgs::new();
            args.set("arg1", num.to_string());
            args.set("arg2", text);
            let mut out = String::new();
            if self
                .i18n
                .read(cx)
                .format_into("video-line", &args, &mut out)
            {
                return out;
            }
        }
        self.i18n
            .read(cx)
            .get("video-no-line-at-this-time")
            .into_owned()
    }

    pub fn line_box_accessible_name(&self, cx: &App) -> String {
        let num = self
            .line_box
            .active_line()
            .map_or(0, |l| l.number)
            .to_string();
        let mut args = FluentArgs::new();
        args.set("arg1", num);
        let mut out = String::new();
        if self
            .i18n
            .read(cx)
            .format_into("video-line-text", &args, &mut out)
        {
            out
        } else {
            self.i18n.read(cx).get("video-line-text").into_owned()
        }
    }

    pub fn line_box_keys_hint(&self, cx: &App) -> String {
        self.i18n
            .read(cx)
            .get("video-enter-applies-esc-reverts")
            .into_owned()
    }

    pub fn strip_buttons(&self, cx: &App) -> Vec<FullscreenStripButton> {
        let i18n = self.i18n.read(cx);
        let playing = self.video_panel.read(cx).is_playing();
        let hint = i18n.get("hotkeys-shift-click-to-set-a");
        let make = |id: &'static str,
                    icon_role: &'static str,
                    name_key: &str,
                    tip: String|
         -> FullscreenStripButton {
            let description = tip.split('\n').next().unwrap_or_default().to_owned();
            FullscreenStripButton {
                id,
                display_mode: 0,
                icon_role,
                accessible_name: i18n.get(name_key).into_owned(),
                tooltip: tip,
                description,
            }
        };
        let exit_name = i18n.get("video-leave-full-screen");
        let exit_tip = format!("{exit_name} (Esc)\n{hint}");
        let play_key = if playing { "video-pause" } else { "video-play" };
        let play_role = if playing { "media-pause" } else { "media-play" };
        let prev_tip = self.video_panel.read(cx).button_tooltip(
            "video-previous-frame",
            "GLOBAL_PREVIOUS_FRAME",
            cx,
        );
        let play_tip = self
            .video_panel
            .read(cx)
            .button_tooltip(play_key, "VIDEO_PLAY_PAUSE", cx);
        let next_tip =
            self.video_panel
                .read(cx)
                .button_tooltip("video-next-frame", "GLOBAL_NEXT_FRAME", cx);
        let play_line_tip = self.video_panel.read(cx).button_tooltip(
            "video-play-the-current-line",
            "AUDIO_PLAY_LINE",
            cx,
        );
        let stop_tip = self.video_panel.read(cx).stop_button_tooltip(cx);
        let speaker_tip = self.speaker_tooltip(cx);
        let speaker_key = if self.muted {
            "video-unmute"
        } else {
            "video-mute"
        };

        vec![
            make(
                "fullscreenPreviousFrame",
                "frame-previous",
                "video-previous-frame",
                prev_tip,
            ),
            make("fullscreenPlayPause", play_role, play_key, play_tip),
            make(
                "fullscreenNextFrame",
                "frame-next",
                "video-next-frame",
                next_tip,
            ),
            make(
                "fullscreenPlayLine",
                "play-line",
                "video-play-the-current-line",
                play_line_tip,
            ),
            make("fullscreenStop", "media-stop", "video-stop", stop_tip),
            make(
                "fullscreenSpeaker",
                self.speaker_icon_role(),
                speaker_key,
                speaker_tip,
            ),
            make(
                "fullscreenExit",
                "view-restore",
                "video-leave-full-screen",
                exit_tip,
            ),
        ]
    }

    /// Handles a left click on either the bottom strip (`on_strip == true`, always swallowed) or
    /// the video picture (`on_strip == false`, toggles play/pause when `video.pauseOnClick`).
    pub fn handle_left_click(
        &mut self,
        on_strip: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.active {
            return false;
        }
        if on_strip {
            self.awake = true;
            self.last_activity = Instant::now();
            cx.notify();
            return true;
        }
        if self.setting_bool(ids::VIDEO_PAUSE_ON_CLICK, self.pause_on_click, cx) {
            self.video_panel
                .update(cx, |v, cx| v.toggle_play_pause_opt(window, cx));
            let playing = self.video_panel.read(cx).is_playing();
            self.note_playback_changed(playing, Instant::now(), cx);
            return true;
        }
        false
    }

    /// Handles a left double-click on the docked video stage (`!active`, enters fullscreen unless
    /// modifiers are held) or on the fullscreen picture (`active`, leaves fullscreen and applies
    /// `grid.setVisibleLineAfterFullScreen`).
    pub fn handle_double_click(&mut self, modifiers: Modifiers, cx: &mut Context<Self>) -> bool {
        if modifiers.shift || modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        if !self.active {
            return self.toggle(0, cx);
        }
        let pts_ms = self.position_ms(cx);
        let apply_visible = self.setting_bool(
            ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN,
            self.set_visible_line_after_fs,
            cx,
        );
        let _ = self.leave(cx);
        if apply_visible {
            if let Some(id) = self.line_box.visible_line_id_at(pts_ms) {
                self.line_box.select_by_id(id);
            }
            self.host_actions
                .push(FullscreenHostAction::SelectVisibleLine {
                    commit_editor: true,
                });
        }
        true
    }

    /// Opens the fullscreen inline Jump-To field and keeps the bar shown until submitted/cancelled.
    pub fn open_jump_to(&mut self, cx: &mut Context<Self>) {
        self.awake = true;
        self.last_activity = Instant::now();
        self.focus_target = FullscreenFocusTarget::JumpToField;
        self.video_panel.update(cx, |v, cx| v.open_jump_to(cx));
        cx.notify();
    }

    pub fn submit_jump_to(&mut self, cx: &mut Context<Self>) -> Result<i64, String> {
        let res = self.video_panel.update(cx, |v, cx| v.submit_jump_to(cx));
        if res.is_ok() {
            self.focus_target = FullscreenFocusTarget::Keys;
        }
        cx.notify();
        res
    }

    pub fn focus_line_box(&mut self, cx: &mut Context<Self>) {
        self.focus_target = FullscreenFocusTarget::LineBoxText;
        cx.notify();
    }

    /// Handles keyboard input inside the fullscreen window (`Tab`, `Space`, `Right`/`Left`, `F6`,
    /// `Ctrl+Up/Down`, `Return`, and layered `Escape` semantics).
    pub fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.active {
            return false;
        }
        self.awake = true;
        self.last_activity = Instant::now();
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;

        if self.focus_target == FullscreenFocusTarget::LineBoxText {
            match key {
                "enter" => {
                    let _ = self.line_box.commit_draft();
                    cx.notify();
                    return true;
                }
                "escape" => {
                    if self.line_box.has_draft() {
                        let _ = self.line_box.revert_draft();
                    } else {
                        self.focus_target = FullscreenFocusTarget::Keys;
                    }
                    cx.notify();
                    return true;
                }
                "up" if mods.control => {
                    let _ = self.line_box.step_line(-1);
                    cx.notify();
                    return true;
                }
                "down" if mods.control => {
                    let _ = self.line_box.step_line(1);
                    cx.notify();
                    return true;
                }
                _ => return false,
            }
        }

        if self.focus_target == FullscreenFocusTarget::JumpToField {
            match key {
                "enter" => {
                    let _ = self.submit_jump_to(cx);
                    return true;
                }
                "escape" => {
                    self.video_panel.update(cx, |v, cx| v.cancel_jump_to(cx));
                    self.focus_target = FullscreenFocusTarget::Keys;
                    cx.notify();
                    return true;
                }
                _ => return false,
            }
        }

        match key {
            "f6" => {
                self.focus_target = if mods.shift {
                    match self.focus_target {
                        FullscreenFocusTarget::Keys => FullscreenFocusTarget::Typeset,
                        FullscreenFocusTarget::Typeset => FullscreenFocusTarget::PreviousFrame,
                        FullscreenFocusTarget::PreviousFrame => FullscreenFocusTarget::LeadingLine,
                        FullscreenFocusTarget::LeadingLine
                        | FullscreenFocusTarget::LineBoxText
                        | FullscreenFocusTarget::JumpToField => FullscreenFocusTarget::Keys,
                    }
                } else {
                    match self.focus_target {
                        FullscreenFocusTarget::Keys => FullscreenFocusTarget::LeadingLine,
                        FullscreenFocusTarget::LeadingLine => FullscreenFocusTarget::PreviousFrame,
                        FullscreenFocusTarget::PreviousFrame => FullscreenFocusTarget::Typeset,
                        FullscreenFocusTarget::Typeset
                        | FullscreenFocusTarget::LineBoxText
                        | FullscreenFocusTarget::JumpToField => FullscreenFocusTarget::Keys,
                    }
                };
                cx.notify();
                true
            }
            "escape" => {
                if self.focus_target != FullscreenFocusTarget::Keys {
                    self.focus_target = FullscreenFocusTarget::Keys;
                    cx.notify();
                    return true;
                }
                self.leave(cx)
            }
            "tab" => {
                self.cycle_bar_mode(cx);
                true
            }
            "space" => {
                self.video_panel
                    .update(cx, |v, cx| v.toggle_play_pause_opt(window, cx));
                let playing = self.video_panel.read(cx).is_playing();
                self.note_playback_changed(playing, Instant::now(), cx);
                true
            }
            "right" => {
                self.video_panel.update(cx, |v, cx| v.step_frame(1, cx));
                cx.notify();
                true
            }
            "left" => {
                self.video_panel.update(cx, |v, cx| v.step_frame(-1, cx));
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn t(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }
}

/// Formats localized monitor names (`Monitor 1`, `Monitor 2`, ...) using `video-monitor`.
pub fn format_monitor_menu_label(index: usize, i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", (index + 1).to_string());
    let mut out = String::new();
    if i18n.format_into("video-monitor", &args, &mut out) {
        out
    } else {
        format!("Monitor {}", index + 1)
    }
}

/// Returns how many monitor entries should be listed in the `Full screen on` submenu.
pub const fn monitor_submenu_count(monitor_count: usize) -> usize {
    let clamped = if monitor_count > i32::MAX as usize {
        i32::MAX
    } else {
        monitor_count as i32
    };
    fullscreen_monitor_entries(clamped) as usize
}

impl Render for VideoFullscreenView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let panel_bg = colour_to_rgba(roles.panel());
        let control_bg = colour_to_rgba(roles.control());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let matte = colour_to_rgba(roles.background());

        let source = self.active_source(cx);
        let meta = source.as_ref().and_then(|s| s.metadata());
        let video_frame = source.as_ref().and_then(|s| s.current_video_frame());
        let subtitle_frame = source.as_ref().and_then(|s| s.current_subtitle_overlay());
        let panel = self.video_panel.read(cx);
        let zoom = panel.zoom();
        let pan = panel.pan();
        let aspect_override = panel.aspect_choice().override_ratio();
        let frame = meta.as_ref().map(|_| panel.current_frame());
        let pts_ms = self.position_ms(cx);
        let zoom_text = SharedString::from(panel.zoom_readout_text(cx));

        if let (Some(frame_idx), Some(vf)) = (frame, video_frame.as_ref()) {
            self.rendered_frame_generation = Some((frame_idx, vf.generation));
            self.pending_frame_generation = None;
        }

        let stage_el = VideoStageElement::new(StagePaintInput {
            shared: Rc::clone(&self.stage),
            matte,
            meta,
            aspect_override,
            script_size: (1280.0, 720.0),
            zoom,
            pan,
            frame,
            pts_ms,
            video_frame,
            subtitle_frame,
            source,
        });

        let mut root = div()
            .id("video-fullscreen-keys")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(matte)
            .text_color(text)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let _ = this.handle_key_down(ev, Some(window), cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _window, cx| {
                let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
                let _ = this.on_pointer_move(pos, false, Instant::now(), cx);
            }));

        let mut picture = div()
            .id("video-fullscreen-stage")
            .relative()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        let _ = this.handle_double_click(ev.modifiers, cx);
                    } else {
                        let _ = this.handle_left_click(false, Some(window), cx);
                    }
                }),
            )
            .child(stage_el);

        if self.is_hint_visible() {
            let hint = self.t("video-press-esc-to-exit-full", cx);
            picture = picture.child(
                div()
                    .id("video-fullscreen-hint")
                    .absolute()
                    .top(px(12.0))
                    .left(px(12.0))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(panel_bg)
                    .border_1()
                    .border_color(border)
                    .child(hint),
            );
        }

        if let Some(err) = self.failure_message(cx) {
            picture = picture.child(
                div()
                    .id("video-fullscreen-failure")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(panel_bg)
                    .child(SharedString::from(err)),
            );
        }

        root = root.child(picture);

        if self.mode == FullscreenMode::Typesetting {
            let line_text = SharedString::from(self.line_box.field_text());
            let keys_hint = SharedString::from(self.line_box_keys_hint(cx));
            let simple_label = self.t("video-simple", cx);
            root = root.child(
                div()
                    .id("fullscreen-typesetting")
                    .h(px(FULLSCREEN_STRIP_BELOW_HEIGHT))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .bg(panel_bg)
                    .border_t_1()
                    .border_color(border)
                    .child(div().flex_1().child(line_text))
                    .child(div().text_color(muted).child(keys_hint))
                    .child(
                        div()
                            .id("fullscreen-mode-simple")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(control_bg)
                            .a11y_button(simple_label.clone())
                            .child(simple_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _window, cx| {
                                    this.set_mode(FullscreenMode::Simple, cx);
                                }),
                            ),
                    ),
            );
        } else if self.is_bar_shown(cx) {
            let strip_h = self.strip_height();
            let typeset_label = self.t("video-typeset", cx);
            let pos_text = SharedString::from(self.position_text(cx));
            let len_text = SharedString::from(self.length_text(cx));
            let line_label = SharedString::from(self.leading_line_accessible_name(cx));
            root = root.child(
                div()
                    .id("video-fullscreen-panel")
                    .h(px(strip_h))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .bg(panel_bg)
                    .border_t_1()
                    .border_color(border)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, window, cx| {
                            let _ = this.handle_left_click(true, Some(window), cx);
                        }),
                    )
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
                        if ev.modifiers.control {
                            let dy = match ev.delta {
                                ScrollDelta::Lines(p) => p.y,
                                ScrollDelta::Pixels(p) => f32::from(p.y) / 120.0,
                            };
                            let notches = if dy > 0.0 {
                                1
                            } else if dy < 0.0 {
                                -1
                            } else {
                                0
                            };
                            if notches != 0 {
                                let _ = this.wheel_volume(notches, cx);
                            }
                        }
                    }))
                    .child(div().flex_1().child(line_label))
                    .child(div().text_color(muted).child(pos_text))
                    .child(div().text_color(muted).child(len_text))
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(control_bg)
                            .child(zoom_text),
                    )
                    .child(
                        div()
                            .id("fullscreen-typeset-btn")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(control_bg)
                            .a11y_button(typeset_label.clone())
                            .child(typeset_label)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _ev, _window, cx| {
                                    this.set_mode(FullscreenMode::Typesetting, cx);
                                }),
                            ),
                    ),
            );
        }

        root
    }
}
