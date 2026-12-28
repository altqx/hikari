use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Div, ElementId, Entity, EventEmitter, FontFeatures, FontWeight, Global,
    MouseButton, MouseDownEvent, Pixels, Render, SharedString, Subscription, Task, Window,
    accesskit, canvas, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_document::{LoadHandle, LoadPhase, LoadProgress};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{SettingValue, WindowId as SettingsWindowId, ids};
use hikari_theme::{
    Colour, ResolvedTheme, Roles, ThemeMetrics, TypeRole, UiFont, UiFontStyled as _,
};

use crate::adapters::{I18nEntity, LocaleChanged, SettingsEntity};
use crate::commands::CommandRegistry;
use crate::controls::{
    Button, Popover, control_focus, icon_element, tab_focused, with_opacity, with_tooltip,
};
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _};
use crate::menu_bar::MenuItem;
use crate::menu_hosts::show_context_menu;
use crate::overlays::ContextMenuSpec;
use crate::shell_windows::active_shell_window;
use crate::status_actions::{StatusAction, status_action};
use crate::theme_bridge::{active_theme, colour_to_rgba};
use crate::widgets::icon_shape;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusAlignment {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSegment {
    pub id: String,
    pub text: SharedString,
    pub tooltip: Option<SharedString>,
    pub alignment: StatusAlignment,
    pub warning: bool,
}

pub type CancelCallback = Arc<dyn Fn() + Send + Sync>;

/// Active progress item displayed in the status bar's progress/cancel slot.
pub struct ProgressSlot {
    pub id: u64,
    pub label: SharedString,
    pub fraction: Option<f32>,
    pub cancellable: bool,
    pub cancelled: bool,
    on_cancel: Option<CancelCallback>,
    load_handle: Option<LoadHandle>,
}

impl ProgressSlot {
    pub fn new(
        id: u64,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
        on_cancel: Option<CancelCallback>,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            fraction: fraction.map(|f| f.clamp(0.0, 1.0)),
            cancellable: on_cancel.is_some(),
            cancelled: false,
            on_cancel,
            load_handle: None,
        }
    }

    /// Creates a progress/cancel slot directly wired to a `hikari-document` [`LoadHandle`].
    pub fn from_load_handle(id: u64, label: impl Into<SharedString>, handle: LoadHandle) -> Self {
        let cancel_handle = handle.clone();
        let progress = handle.progress();
        Self {
            id,
            label: label.into(),
            fraction: progress_fraction(progress),
            cancellable: true,
            cancelled: handle.is_cancelled(),
            on_cancel: Some(Arc::new(move || cancel_handle.cancel())),
            load_handle: Some(handle),
        }
    }

    pub fn cancel(&mut self) -> bool {
        if !self.cancellable || self.cancelled {
            return false;
        }
        self.cancelled = true;
        if let Some(cb) = &self.on_cancel {
            cb();
        }
        true
    }

    /// Polls the attached [`LoadHandle`] and returns true if the fraction or terminal phase changed.
    pub fn sync_load_handle(&mut self) -> Option<LoadPhase> {
        let handle = self.load_handle.as_ref()?;
        let prog = handle.progress();
        self.fraction = progress_fraction(prog);
        self.cancelled = handle.is_cancelled();
        Some(prog.phase)
    }
}

pub(crate) fn tabular_figures() -> FontFeatures {
    static TNUM: OnceLock<FontFeatures> = OnceLock::new();
    TNUM.get_or_init(|| FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)])))
        .clone()
}

fn progress_fraction(progress: LoadProgress) -> Option<f32> {
    if progress.total_bytes == 0 && !matches!(progress.phase, LoadPhase::Done) {
        None
    } else {
        Some(progress.fraction().clamp(0.0, 1.0))
    }
}

/// Formats localized selection count using `status-bar.ftl` message IDs.
pub fn format_selection_status(i18n: &I18n, selected: usize, hidden: usize) -> String {
    if selected == 0 {
        return String::new();
    }
    let mut out = if selected == 1 {
        i18n.get("status-bar-1-line-selected").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(selected as i64));
        i18n.format("status-bar-lines-selected", &args)
    };
    if hidden > 0 {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(hidden as i64));
        out.push(' ');
        out.push_str(&i18n.format("status-bar-hidden", &args));
    }
    out
}

pub fn format_plugins_busy(i18n: &I18n, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(count as i64));
    i18n.format("status-bar-plugin-s-working", &args)
}

pub const STATUS_BAR_FIELD_COUNT: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum StatusBarField {
    HelpText = 0,
    VideoScale = 1,
    VideoZoom = 2,
    VideoDuration = 3,
    FramesPerSecond = 4,
    VideoResolution = 5,
    AspectRatio = 6,
    SubtitlesResolution = 7,
    VideoName = 8,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceGeometry {
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AspectPair {
    pub width: i32,
    pub height: i32,
}

/// Computes the reduced display aspect pair matching HikariSub legacy divisor reduction.
pub fn source_aspect(source: SourceGeometry) -> AspectPair {
    let mut ar_width = if source.sar_num <= 0 || source.sar_den <= 0 {
        source.width
    } else {
        ((source.width as f32) * ((source.sar_num as f32) / (source.sar_den as f32))) as i32
    };
    let mut ar_height = source.height;
    if ar_width == 0 && ar_height == 0 {
        return AspectPair::default();
    }
    loop {
        let mut divided = false;
        for d in (2..=10).rev() {
            if ar_width % d == 0 && ar_height % d == 0 {
                ar_width /= d;
                ar_height /= d;
                divided = true;
                break;
            }
        }
        if !divided {
            break;
        }
    }
    AspectPair {
        width: ar_width,
        height: ar_height,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusBarInputs {
    pub document: bool,
    pub document_key: usize,
    pub ass: bool,
    pub script_width: i32,
    pub script_height: i32,
    pub video: bool,
    pub client_width: i32,
    pub frame_width: i32,
    pub frame_height: i32,
    pub zoom_percent: f32,
    pub zoom_fit: bool,
    pub duration_ms: i64,
    pub fps: f32,
    pub aspect: AspectPair,
    pub video_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusBarFields {
    pub text: [String; STATUS_BAR_FIELD_COUNT],
    pub mismatch: bool,
}

impl StatusBarFields {
    pub fn get(&self, field: StatusBarField) -> &str {
        &self.text[field as usize]
    }
}

fn format_resolution(width: i32, height: i32) -> String {
    format!("{width} \u{00D7} {height}")
}

fn format_duration_ms(ms: i64) -> String {
    let ms = ms.max(0);
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

fn format_ass_time_ms(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    let hours = cs / 360_000;
    let minutes = (cs / 6_000) % 60;
    let seconds = (cs / 100) % 60;
    let centis = cs % 100;
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

fn format_legacy_float(value: f32) -> String {
    let s = format!("{value:.3}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" || trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn path_file_name(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let normalized = path.replace('\\', "/");
    Path::new(&normalized)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or(normalized)
}

/// Pure status-bar field formatting, mismatch tracking, tooltips, and elapsed progress formatting.
pub struct StatusBarController;

impl StatusBarController {
    pub fn fields_for(input: &StatusBarInputs) -> StatusBarFields {
        let mut out = StatusBarFields::default();
        if input.video {
            if input.frame_width > 0 {
                let scale = ((input.client_width as f32 / input.frame_width as f32) * 100.0) as i32;
                let zoom = (input.zoom_percent * 100.0).round() as i32;
                out.text[StatusBarField::VideoScale as usize] = scale.to_string();
                out.text[StatusBarField::VideoZoom as usize] = zoom.to_string();
                out.text[StatusBarField::VideoResolution as usize] =
                    format_resolution(input.frame_width, input.frame_height);
            }
            out.text[StatusBarField::VideoDuration as usize] =
                format_duration_ms(input.duration_ms);
            out.text[StatusBarField::FramesPerSecond as usize] = format_legacy_float(input.fps);
            out.text[StatusBarField::AspectRatio as usize] =
                format!("{} : {}", input.aspect.width, input.aspect.height);
            out.text[StatusBarField::VideoName as usize] = path_file_name(&input.video_path);
        }
        if input.document && input.ass {
            out.text[StatusBarField::SubtitlesResolution as usize] =
                format_resolution(input.script_width, input.script_height);
        }
        out
    }

    pub fn next_mismatch(
        last: &StatusBarInputs,
        input: &StatusBarInputs,
        mut mismatch: bool,
    ) -> bool {
        let subs_event = input.document_key != last.document_key
            || input.document != last.document
            || input.ass != last.ass
            || input.script_width != last.script_width
            || input.script_height != last.script_height
            || (!input.video && last.video);
        let video_event = input.video
            && input.frame_width > 0
            && (!last.video
                || last.frame_width <= 0
                || input.video_path != last.video_path
                || input.frame_width != last.frame_width
                || input.frame_height != last.frame_height);
        let differs =
            input.frame_width != input.script_width || input.frame_height != input.script_height;
        if subs_event {
            mismatch =
                input.document && input.ass && input.video && input.frame_width > 0 && differs;
        }
        if video_event {
            mismatch = input.document && differs;
        }
        mismatch
    }

    pub fn tooltips_for(i18n: &I18n, timecodes_file: &str) -> [String; STATUS_BAR_FIELD_COUNT] {
        let mut tips: [String; STATUS_BAR_FIELD_COUNT] = std::array::from_fn(|_| String::new());
        tips[StatusBarField::VideoZoom as usize] = i18n.get("status-bar-video-zoom").into_owned();
        tips[StatusBarField::VideoDuration as usize] =
            i18n.get("status-bar-video-duration").into_owned();
        tips[StatusBarField::FramesPerSecond as usize] = if timecodes_file.is_empty() {
            i18n.get("status-bar-frames-per-second").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(path_file_name(timecodes_file)));
            i18n.format("status-bar-frames-per-second-average-of", &args)
        };
        tips[StatusBarField::SubtitlesResolution as usize] =
            i18n.get("status-bar-subtitles-resolution").into_owned();
        tips[StatusBarField::VideoName as usize] =
            i18n.get("status-bar-video-file-name").into_owned();
        tips
    }
}

pub type ProgressClock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Formats timed progress messages in the first status-bar field (`status-bar-time-elapsed`).
pub struct StatusBarProgress {
    clock: ProgressClock,
    start_ms: i64,
    title: String,
    status_text: String,
    changes: usize,
}

impl Default for StatusBarProgress {
    fn default() -> Self {
        Self::new(Arc::new(|| 0))
    }
}

impl StatusBarProgress {
    pub fn new(clock: ProgressClock) -> Self {
        Self {
            clock,
            start_ms: 0,
            title: String::new(),
            status_text: String::new(),
            changes: 0,
        }
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn change_count(&self) -> usize {
        self.changes
    }

    pub fn set_status_text(&mut self, text: impl Into<String>) {
        let next = text.into();
        if self.status_text != next {
            self.status_text = next;
            self.changes += 1;
        }
    }

    pub fn start(&mut self, title: &str, i18n: &I18n) {
        self.start_ms = (self.clock)();
        if title.is_empty() {
            return;
        }
        self.title = title.to_owned();
        let elapsed = ((self.clock)() - self.start_ms).max(0);
        let text = format_elapsed_progress(&self.title, 0, elapsed, i18n);
        self.set_status_text(text);
    }

    pub fn set_progress(&mut self, percent: i32, i18n: &I18n) {
        let elapsed = ((self.clock)() - self.start_ms).max(0);
        let text = format_elapsed_progress(&self.title, percent, elapsed, i18n);
        self.set_status_text(text);
    }

    pub fn end(&mut self) {
        self.set_status_text(String::new());
    }
}

fn format_elapsed_progress(title: &str, percent: i32, elapsed_ms: i64, i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(format_ass_time_ms(elapsed_ms)));
    let elapsed_str = i18n.format("status-bar-time-elapsed", &args);
    format!("{title} {percent}%. {elapsed_str}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusBarEvent {
    ProgressCancelled(u64),
}

/// Toggles `item_id` in `statusBar.hiddenItems` and returns `true` when `item_id` is now hidden.
pub fn toggle_status_bar_item_visibility(
    settings: &Entity<SettingsEntity>,
    item_id: &str,
    cx: &mut App,
) -> bool {
    if item_id.is_empty() {
        return false;
    }
    let mut rows = settings
        .read(cx)
        .list(ids::STATUS_BAR_HIDDEN_ITEMS, SettingsWindowId(0));
    let was_hidden = rows.iter().any(|entry| entry == item_id);
    if was_hidden {
        rows.retain(|entry| entry != item_id);
    } else {
        rows.push(item_id.to_owned());
    }
    let _ = settings.update(cx, |s, cx| {
        s.set(ids::STATUS_BAR_HIDDEN_ITEMS, SettingValue::List(rows), cx)
    });
    !was_hidden
}

/// A plugin that works in the background now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingPlugin {
    pub id: SharedString,
    pub name: SharedString,
    pub what: SharedString,
}

pub type StopPlugin = Rc<dyn Fn(&str, &mut App)>;

/// How a plugin's status item is coloured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PluginStatusTone {
    #[default]
    Normal,
    Warning,
    Danger,
}

/// A status item a plugin shows at the end of the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStatusItem {
    /// Key the `statusBar.hiddenItems` setting stores when the user hides the item.
    pub key: String,
    pub title: SharedString,
    pub plugin_name: SharedString,
    pub text: SharedString,
    pub icon: Option<SharedString>,
    pub tooltip: SharedString,
    pub tone: PluginStatusTone,
    /// Whether the plugin shows the item; the right-click menu lists it either way.
    pub visible: bool,
    /// Command run when the item is clicked; `None` draws plain text.
    pub command: Option<String>,
    /// The shell windows without the item, where its plugin is off.
    pub absent_in: BTreeSet<SettingsWindowId>,
}

/// Command the status bar's right-click menu runs with `{"key": …}` to hide or show a plugin item.
pub const STATUS_BAR_TOGGLE_ITEM: &str = "STATUS_BAR_TOGGLE_ITEM";

#[derive(Default)]
struct StatusBars {
    bars: BTreeMap<SettingsWindowId, Entity<StatusBarHost>>,
    hidden_items: BTreeSet<String>,
    review_waiting: usize,
    plugin_items: Vec<PluginStatusItem>,
    working: Option<(Vec<WorkingPlugin>, StopPlugin)>,
}

impl Global for StatusBars {}

/// Makes `bar` the status bar of the shell window `window`.
pub fn install_status_bar(window: SettingsWindowId, bar: Entity<StatusBarHost>, cx: &mut App) {
    let bars = cx.default_global::<StatusBars>();
    bars.bars.insert(window, bar.clone());
    let (hidden, waiting) = (bars.hidden_items.clone(), bars.review_waiting);
    let (items, working) = (bars.plugin_items.clone(), bars.working.clone());
    bar.update(cx, |bar, cx| {
        bar.set_hidden_items(hidden, cx);
        bar.set_review_waiting(waiting, cx);
        bar.set_plugin_items(items_in(window, &items), cx);
        if let Some((working, stop)) = working {
            bar.set_working_plugins(working, stop, cx);
        }
    });
}

pub fn status_bar_in(window: SettingsWindowId, cx: &App) -> Option<Entity<StatusBarHost>> {
    cx.try_global::<StatusBars>()?.bars.get(&window).cloned()
}

pub(crate) fn forget_status_bar(window: SettingsWindowId, cx: &mut App) {
    cx.default_global::<StatusBars>().bars.remove(&window);
}

/// Hides the fields `hidden` in the status bar of every window, also in those opened later.
pub fn hide_status_items(hidden: BTreeSet<String>, cx: &mut App) {
    let bars = cx.default_global::<StatusBars>();
    bars.hidden_items.clone_from(&hidden);
    for bar in status_bars(cx) {
        bar.update(cx, |bar, cx| bar.set_hidden_items(hidden.clone(), cx));
    }
}

/// [`StatusBarHost::set_review_waiting`] in every window, also in those opened later.
pub fn set_review_waiting(waiting: usize, cx: &mut App) {
    cx.default_global::<StatusBars>().review_waiting = waiting;
    for bar in status_bars(cx) {
        bar.update(cx, |bar, cx| bar.set_review_waiting(waiting, cx));
    }
}

/// [`StatusBarHost::set_plugin_items`] in every window, also in those opened later.
pub fn set_plugin_status_items(items: Vec<PluginStatusItem>, cx: &mut App) {
    let bars = cx.default_global::<StatusBars>();
    bars.plugin_items.clone_from(&items);
    for (window, bar) in bars.bars.clone() {
        let items = items_in(window, &items);
        bar.update(cx, |bar, cx| bar.set_plugin_items(items, cx));
    }
}

fn items_in(window: SettingsWindowId, items: &[PluginStatusItem]) -> Vec<PluginStatusItem> {
    let shown = items
        .iter()
        .filter(|item| !item.absent_in.contains(&window));
    shown.cloned().collect()
}

/// [`StatusBarHost::set_working_plugins`] in every window, also in those opened later.
pub fn set_working_plugins(working: Vec<WorkingPlugin>, stop: StopPlugin, cx: &mut App) {
    let bars = cx.default_global::<StatusBars>();
    bars.working = Some((working.clone(), Rc::clone(&stop)));
    for bar in status_bars(cx) {
        bar.update(cx, |bar, cx| {
            bar.set_working_plugins(working.clone(), Rc::clone(&stop), cx);
        });
    }
}

/// The status bar of every shell window.
pub fn status_bars(cx: &App) -> Vec<Entity<StatusBarHost>> {
    cx.try_global::<StatusBars>()
        .map(|bars| bars.bars.values().cloned().collect())
        .unwrap_or_default()
}

/// Shows `text` in the active window's status message field until another message replaces it;
/// empty text clears it. Returns `false` when that window has no status bar.
pub fn set_status_text(text: impl Into<SharedString>, cx: &mut App) -> bool {
    set_status_text_in(active_shell_window(cx), text, cx)
}

/// [`set_status_text`] in `window`.
pub fn set_status_text_in(
    window: SettingsWindowId,
    text: impl Into<SharedString>,
    cx: &mut App,
) -> bool {
    let Some(bar) = status_bar_in(window, cx) else {
        return false;
    };
    let text = text.into();
    bar.update(cx, |bar, cx| bar.set_status_text(text, cx));
    true
}

/// Shows `text` in the active window's status message field for `duration`, unless a later
/// message replaces it first. Returns `false` when that window has no status bar.
pub fn show_status_message(
    text: impl Into<SharedString>,
    duration: Duration,
    cx: &mut App,
) -> bool {
    show_status_message_in(active_shell_window(cx), text, duration, cx)
}

/// [`show_status_message`] in `window`.
pub fn show_status_message_in(
    window: SettingsWindowId,
    text: impl Into<SharedString>,
    duration: Duration,
    cx: &mut App,
) -> bool {
    let Some(bar) = status_bar_in(window, cx) else {
        return false;
    };
    let text = text.into();
    bar.update(cx, |bar, cx| bar.show_status_message(text, duration, cx));
    true
}

/// Bottom status bar host with left/right segments and a cancellable progress slot.
pub struct StatusBarHost {
    i18n: Entity<I18nEntity>,
    segments: Vec<StatusSegment>,
    hidden_items: BTreeSet<String>,
    selection_counts: Option<(usize, usize)>,
    save_status: Option<&'static str>,
    last_status_inputs: StatusBarInputs,
    status_timecodes_file: String,
    has_status_inputs: bool,
    resolution_mismatch: bool,
    progress: Option<ProgressSlot>,
    next_progress_id: u64,
    cached_i18n_gen: u64,
    cached_stop_label: SharedString,
    review_waiting: usize,
    actions: Vec<StatusAction>,
    plugin_items: Vec<PluginStatusItem>,
    working: Vec<WorkingPlugin>,
    stop_plugin: Option<StopPlugin>,
    working_open: bool,
    working_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    status_text: SharedString,
    status_text_clear: Option<Task<()>>,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<StatusBarEvent> for StatusBarHost {}

impl StatusBarHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            segments: Vec::new(),
            hidden_items: BTreeSet::new(),
            selection_counts: None,
            save_status: None,
            last_status_inputs: StatusBarInputs::default(),
            status_timecodes_file: String::new(),
            has_status_inputs: false,
            resolution_mismatch: false,
            progress: None,
            next_progress_id: 1,
            cached_i18n_gen: 0,
            cached_stop_label: SharedString::default(),
            review_waiting: 0,
            actions: Vec::new(),
            plugin_items: Vec::new(),
            working: Vec::new(),
            stop_plugin: None,
            working_open: false,
            working_anchor: Rc::default(),
            status_text: SharedString::default(),
            status_text_clear: None,
            _i18n_sub: None,
        }
    }

    /// Shows `text` in the filling message field after the review count; empty text clears it.
    pub fn set_status_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.status_text_clear = None;
        let text = text.into();
        if self.status_text != text {
            self.status_text = text;
            cx.notify();
        }
    }

    /// Shows `text` in the message field for `duration`, unless a later message replaces it first.
    pub fn show_status_message(
        &mut self,
        text: impl Into<SharedString>,
        duration: Duration,
        cx: &mut Context<Self>,
    ) {
        self.set_status_text(text, cx);
        self.status_text_clear = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                this.status_text_clear = None;
                this.status_text = SharedString::default();
                cx.notify();
            });
        }));
    }

    pub fn status_text(&self) -> &SharedString {
        &self.status_text
    }

    /// Shows "N AI change(s) to review" while AI review has changes waiting; clicking it opens Review.
    pub fn set_review_waiting(&mut self, waiting: usize, cx: &mut Context<Self>) {
        if self.review_waiting != waiting {
            self.review_waiting = waiting;
            cx.notify();
        }
    }

    /// Replaces the items at the start of the status bar.
    pub fn set_actions(&mut self, actions: Vec<StatusAction>, cx: &mut Context<Self>) {
        if self.actions != actions {
            self.actions = actions;
            cx.notify();
        }
    }

    /// Replaces the plugin status items shown after the video file name.
    pub fn set_plugin_items(&mut self, items: Vec<PluginStatusItem>, cx: &mut Context<Self>) {
        if self.plugin_items != items {
            self.plugin_items = items;
            cx.notify();
        }
    }

    /// Shows how many plugins work in the background. A click lists them, each with a Stop button
    /// that calls `stop`.
    pub fn set_working_plugins(
        &mut self,
        working: Vec<WorkingPlugin>,
        stop: StopPlugin,
        cx: &mut Context<Self>,
    ) {
        self.working_open &= !working.is_empty();
        self.working = working;
        self.stop_plugin = Some(stop);
        cx.notify();
    }

    fn working_field(
        &self,
        dir: LayoutDirection,
        palette: StatusBarPalette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let roles = active_theme(cx).roles;
        let radius = px(ThemeMetrics::RADIUS);
        let hover_bg = colour_to_rgba(palette.hover);
        let pressed_bg = colour_to_rgba(palette.pressed);
        let mut count = FluentArgs::new();
        count.set("count", self.working.len());
        let i18n = self.i18n.read(cx).runtime();
        let name = SharedString::from(i18n.format("status-bar-plugin-s-working", &count));
        let icon = icon_element("run-busy", 14.0, roles.text(), false, window, cx);
        let anchor = Rc::clone(&self.working_anchor);
        let button = div()
            .id("hikari-status-plugins-working")
            .a11y_button(name.clone())
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .px(px(STATUS_PILL_PADDING_X))
            .py(px(STATUS_PILL_PADDING_Y))
            .rounded(radius)
            .cursor_pointer()
            .when(self.working_open, |d| d.bg(pressed_bg))
            .when(!self.working_open, |d| {
                d.hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(pressed_bg))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.working_open = true;
                cx.notify();
            }))
            .children(icon)
            .child(
                div()
                    .font_features(tabular_figures())
                    .child(self.working.len().to_string()),
            );
        div()
            .relative()
            .flex()
            .items_center()
            .h_full()
            .child(with_tooltip(button, Some(name)))
            .child(
                canvas(
                    move |bounds, _, _| anchor.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }

    fn working_popover(&self, dir: LayoutDirection, cx: &Context<Self>) -> Popover {
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        let i18n = self.i18n.read(cx);
        let title = i18n.get("status-bar-plugins-working").into_owned();
        let stop_label = SharedString::from(i18n.get("status-bar-stop").into_owned());
        let close = |cx: &Context<Self>| {
            let bar = cx.entity().downgrade();
            move |_: &mut Window, cx: &mut App| {
                let _ = bar.update(cx, |bar, cx| {
                    bar.working_open = false;
                    cx.notify();
                });
            }
        };
        let row = |(ix, plugin): (usize, &WorkingPlugin)| {
            let (stop, id) = (self.stop_plugin.clone(), plugin.id.clone());
            let texts = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .text_align_for(dir)
                .child(div().truncate().child(plugin.name.clone()))
                .child(
                    div()
                        .truncate()
                        .text_color(muted)
                        .child(plugin.what.clone()),
                );
            div()
                .min_w(px(280.0))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(12.0))
                .child(texts)
                .child(
                    Button::new(("hikari-status-plugin-stop", ix), stop_label.clone())
                        .danger()
                        .aria_label(format!("{stop_label}: {}", plugin.name))
                        .on_click(move |_, _, cx| {
                            let (stop, id) = (stop.clone(), id.clone());
                            cx.defer(move |cx| {
                                if let Some(stop) = stop {
                                    stop(&id, cx);
                                }
                            });
                        }),
                )
        };
        Popover::new(
            "hikari-status-plugins-working-popover",
            self.working_anchor.get(),
            title,
        )
        .show_title(true)
        .on_keep(close(cx))
        .on_revert(close(cx))
        .children(self.working.iter().enumerate().map(row))
    }

    pub fn plugin_items(&self) -> &[PluginStatusItem] {
        &self.plugin_items
    }

    fn open_plugin_items_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_items.is_empty() {
            return;
        }
        let rows = self
            .plugin_items
            .iter()
            .map(|item| {
                MenuItem::literal(STATUS_BAR_TOGGLE_ITEM, item.title.clone())
                    .args(serde_json::json!({ "key": item.key }))
                    .help(item.plugin_name.clone())
                    .checked(!self.hidden_items.contains(&item.key))
                    .into()
            })
            .collect();
        show_context_menu(window, cx, ContextMenuSpec::new(position, rows));
    }

    pub fn hidden_items(&self) -> &BTreeSet<String> {
        &self.hidden_items
    }

    pub fn is_segment_hidden(&self, id: &str) -> bool {
        self.hidden_items.contains(id)
    }

    /// Replaces the set of hidden status bar segment IDs (`statusBar.hiddenItems`) and repaints if changed.
    pub fn set_hidden_items(&mut self, hidden: BTreeSet<String>, cx: &mut Context<Self>) -> bool {
        if self.hidden_items == hidden {
            return false;
        }
        self.hidden_items = hidden;
        cx.notify();
        true
    }

    /// Returns segments currently visible after applying `statusBar.hiddenItems`.
    pub fn visible_segments(&self) -> Vec<&StatusSegment> {
        self.segments
            .iter()
            .filter(|seg| !self.hidden_items.contains(&seg.id))
            .collect()
    }

    fn ensure_i18n_sub(&mut self, cx: &mut Context<Self>) {
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |this, _, _: &LocaleChanged, cx| {
                this.refresh_i18n(cx);
                cx.notify();
            }));
        }
    }

    fn refresh_i18n(&mut self, cx: &mut Context<Self>) {
        let i18n_gen = self.i18n.read(cx).generation();
        if self.cached_i18n_gen == i18n_gen {
            return;
        }
        let (stop_label, selection_text) = {
            let entity = self.i18n.read(cx);
            let stop = SharedString::from(entity.get("status-bar-stop").into_owned());
            let selection = self.selection_counts.map(|(selected, hidden)| {
                format_selection_status(entity.runtime(), selected, hidden)
            });
            (stop, selection)
        };
        self.cached_stop_label = stop_label;
        self.cached_i18n_gen = i18n_gen;
        if let Some(text) = selection_text {
            if text.is_empty() {
                self.segments.retain(|s| s.id != "selection");
            } else if let Some(existing) = self.segments.iter_mut().find(|s| s.id == "selection") {
                existing.text = SharedString::from(text);
            } else {
                self.segments.push(StatusSegment {
                    id: "selection".to_owned(),
                    text: SharedString::from(text),
                    tooltip: None,
                    alignment: StatusAlignment::Left,
                    warning: false,
                });
            }
        }
        self.write_save_status(cx);
        if self.has_status_inputs {
            let i18n = self.i18n.read(cx).runtime();
            Self::write_status_segments(
                &mut self.segments,
                &self.last_status_inputs,
                &self.status_timecodes_file,
                self.resolution_mismatch,
                i18n,
            );
        }
    }

    pub fn segment(&self, id: &str) -> Option<&StatusSegment> {
        self.segments.iter().find(|s| s.id == id)
    }

    pub fn resolution_mismatch(&self) -> bool {
        self.resolution_mismatch
    }

    /// Updates right-aligned document/video status segments and mismatch warning highlight.
    pub fn set_document_and_video_status(
        &mut self,
        input: &StatusBarInputs,
        timecodes_file: &str,
        cx: &mut Context<Self>,
    ) {
        self.ensure_i18n_sub(cx);
        self.resolution_mismatch = StatusBarController::next_mismatch(
            &self.last_status_inputs,
            input,
            self.resolution_mismatch,
        );
        self.last_status_inputs = input.clone();
        self.status_timecodes_file = timecodes_file.to_owned();
        self.has_status_inputs = true;
        let i18n = self.i18n.read(cx).runtime();
        Self::write_status_segments(
            &mut self.segments,
            input,
            timecodes_file,
            self.resolution_mismatch,
            i18n,
        );
        cx.notify();
    }

    fn upsert_segment_raw(
        segments: &mut Vec<StatusSegment>,
        id: &str,
        text: impl Into<SharedString>,
        tooltip: Option<SharedString>,
        alignment: StatusAlignment,
        warning: bool,
    ) {
        let text = text.into();
        if let Some(existing) = segments.iter_mut().find(|s| s.id == id) {
            existing.text = text;
            existing.tooltip = tooltip;
            existing.alignment = alignment;
            existing.warning = warning;
        } else {
            segments.push(StatusSegment {
                id: id.to_owned(),
                text,
                tooltip,
                alignment,
                warning,
            });
        }
    }

    fn write_status_segments(
        segments: &mut Vec<StatusSegment>,
        input: &StatusBarInputs,
        timecodes_file: &str,
        mismatch: bool,
        i18n: &I18n,
    ) {
        let fields = StatusBarController::fields_for(input);
        let tips = StatusBarController::tooltips_for(i18n, timecodes_file);

        let fmt1 = |key: &str, arg1: &str| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(arg1));
            i18n.format(key, &args)
        };

        if input.video {
            let zoom_value = if input.zoom_fit {
                i18n.get("video-fit").into_owned()
            } else {
                fmt1("status-bar-text", fields.get(StatusBarField::VideoZoom))
            };
            let zoom_text = fmt1("status-bar-zoom", &zoom_value);
            let dur_text = fmt1(
                "status-bar-length",
                fields.get(StatusBarField::VideoDuration),
            );
            let fps_text = fmt1(
                "status-bar-fps",
                fields.get(StatusBarField::FramesPerSecond),
            );
            let vid_res_text = fmt1(
                "status-bar-video",
                fields.get(StatusBarField::VideoResolution),
            );
            let mut res_tip_args = FluentArgs::new();
            res_tip_args.set(
                "arg1",
                FluentValue::from(fields.get(StatusBarField::AspectRatio)),
            );
            res_tip_args.set(
                "arg2",
                FluentValue::from(fields.get(StatusBarField::VideoScale)),
            );
            let res_tip = i18n.format(
                "status-bar-video-resolution-aspect-ratio-shown",
                &res_tip_args,
            );

            Self::upsert_segment_raw(
                segments,
                "video_zoom",
                zoom_text,
                Some(SharedString::from(
                    tips[StatusBarField::VideoZoom as usize].clone(),
                )),
                StatusAlignment::Right,
                false,
            );
            Self::upsert_segment_raw(
                segments,
                "video_resolution",
                vid_res_text,
                Some(SharedString::from(res_tip)),
                StatusAlignment::Right,
                false,
            );
            Self::upsert_segment_raw(
                segments,
                "frames_per_second",
                fps_text,
                Some(SharedString::from(
                    tips[StatusBarField::FramesPerSecond as usize].clone(),
                )),
                StatusAlignment::Right,
                false,
            );
            Self::upsert_segment_raw(
                segments,
                "video_duration",
                dur_text,
                Some(SharedString::from(
                    tips[StatusBarField::VideoDuration as usize].clone(),
                )),
                StatusAlignment::Right,
                false,
            );
            Self::upsert_segment_raw(
                segments,
                "video_name",
                fields.get(StatusBarField::VideoName).to_owned(),
                Some(SharedString::from(
                    tips[StatusBarField::VideoName as usize].clone(),
                )),
                StatusAlignment::Right,
                false,
            );
        } else {
            segments.retain(|s| {
                !matches!(
                    s.id.as_str(),
                    "video_zoom"
                        | "video_resolution"
                        | "frames_per_second"
                        | "video_duration"
                        | "video_name"
                )
            });
        }

        if input.document && input.ass {
            let subs_text = fmt1(
                "status-bar-subtitles",
                fields.get(StatusBarField::SubtitlesResolution),
            );
            Self::upsert_segment_raw(
                segments,
                "subtitles_resolution",
                subs_text,
                Some(SharedString::from(
                    tips[StatusBarField::SubtitlesResolution as usize].clone(),
                )),
                StatusAlignment::Right,
                mismatch,
            );
        } else {
            segments.retain(|s| s.id != "subtitles_resolution");
        }
    }

    pub fn set_selection_counts(&mut self, selected: usize, hidden: usize, cx: &mut Context<Self>) {
        self.ensure_i18n_sub(cx);
        self.selection_counts = Some((selected, hidden));
        let text = format_selection_status(self.i18n.read(cx).runtime(), selected, hidden);
        if text.is_empty() {
            self.remove_segment("selection", cx);
        } else {
            self.set_segment("selection", text, None, StatusAlignment::Left, cx);
        }
    }

    /// Shows how the last save of the open document went; `None` when there is nothing to say.
    pub fn set_save_status(&mut self, text_ftl: Option<&'static str>, cx: &mut Context<Self>) {
        self.ensure_i18n_sub(cx);
        if self.save_status != text_ftl {
            self.save_status = text_ftl;
            self.write_save_status(cx);
            cx.notify();
        }
    }

    fn write_save_status(&mut self, cx: &App) {
        self.segments.retain(|segment| segment.id != "save");
        if let Some(text_ftl) = self.save_status {
            self.segments.push(StatusSegment {
                id: "save".to_owned(),
                text: self.i18n.read(cx).get(text_ftl).into_owned().into(),
                tooltip: None,
                alignment: StatusAlignment::Left,
                warning: false,
            });
        }
    }

    pub fn selection_status_text(&self) -> &str {
        self.segments
            .iter()
            .find(|s| s.id == "selection")
            .map_or("", |s| s.text.as_ref())
    }

    pub fn cached_stop_label(&self) -> &SharedString {
        &self.cached_stop_label
    }

    pub fn segments(&self) -> &[StatusSegment] {
        &self.segments
    }

    pub fn set_segment(
        &mut self,
        id: impl Into<String>,
        text: impl Into<SharedString>,
        tooltip: Option<SharedString>,
        alignment: StatusAlignment,
        cx: &mut Context<Self>,
    ) {
        let id = id.into();
        let text = text.into();
        if let Some(existing) = self.segments.iter_mut().find(|s| s.id == id) {
            if existing.text == text
                && existing.tooltip == tooltip
                && existing.alignment == alignment
            {
                return;
            }
            existing.text = text;
            existing.tooltip = tooltip;
            existing.alignment = alignment;
        } else {
            self.segments.push(StatusSegment {
                id,
                text,
                tooltip,
                alignment,
                warning: false,
            });
        }
        cx.notify();
    }

    pub fn remove_segment(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let before = self.segments.len();
        self.segments.retain(|s| s.id != id);
        let removed = self.segments.len() != before;
        if removed {
            cx.notify();
        }
        removed
    }

    pub fn start_progress(
        &mut self,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
        on_cancel: Option<CancelCallback>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_progress_id;
        self.next_progress_id += 1;
        self.progress = Some(ProgressSlot::new(id, label, fraction, on_cancel));
        cx.notify();
        id
    }

    pub fn attach_load_progress(
        &mut self,
        label: impl Into<SharedString>,
        handle: LoadHandle,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_progress_id;
        self.next_progress_id += 1;
        self.progress = Some(ProgressSlot::from_load_handle(id, label, handle));
        cx.notify();
        id
    }

    pub fn update_progress(
        &mut self,
        id: u64,
        fraction: Option<f32>,
        label: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.progress.as_mut() else {
            return;
        };
        if slot.id != id {
            return;
        }
        slot.fraction = fraction.map(|f| f.clamp(0.0, 1.0));
        if let Some(lbl) = label {
            slot.label = lbl;
        }
        cx.notify();
    }

    pub fn sync_load_progress(&mut self, cx: &mut Context<Self>) {
        let clear = if let Some(slot) = self.progress.as_mut() {
            match slot.sync_load_handle() {
                Some(LoadPhase::Done | LoadPhase::Cancelled | LoadPhase::Failed) => true,
                Some(_) => {
                    cx.notify();
                    false
                }
                None => false,
            }
        } else {
            false
        };
        if clear {
            self.progress = None;
            cx.notify();
        }
    }

    pub fn clear_progress(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.progress.as_ref().is_some_and(|p| p.id == id) {
            self.progress = None;
            cx.notify();
        }
    }

    pub fn progress(&self) -> Option<&ProgressSlot> {
        self.progress.as_ref()
    }

    pub fn cancel_active_progress(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(slot) = self.progress.as_mut() else {
            return false;
        };
        let id = slot.id;
        if slot.cancel() {
            cx.emit(StatusBarEvent::ProgressCancelled(id));
            cx.notify();
            true
        } else {
            false
        }
    }
}

/// qt-final's `StatusBar.implicitHeight`: 24 px, or taller when the program font needs it.
pub fn status_bar_height(cx: &App) -> f32 {
    let line = UiFont::current(cx).role_line_height(TypeRole::CAPTION);
    ThemeMetrics::STATUS_BAR_HEIGHT.max(f32::from(line))
}
const STATUS_MARGIN: f32 = 8.0;
const STATUS_ITEM_GAP: f32 = 2.0;
const STATUS_GROUP_GAP: f32 = 6.0;
pub(crate) const STATUS_PILL_PADDING_X: f32 = 6.0;
pub(crate) const STATUS_PILL_PADDING_Y: f32 = 2.0;
const STATUS_DIVIDER_HEIGHT: f32 = 12.0;
const LABEL_SENTINEL: &str = "\u{E000}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StatusBarPalette {
    pub(crate) divider: Colour,
    pub(crate) hover: Colour,
    pub(crate) pressed: Colour,
    pub(crate) warning_bg: Colour,
    pub(crate) warning_hover: Colour,
    pub(crate) warning_pressed: Colour,
    pub(crate) warning_border: Option<Colour>,
    pub(crate) danger_bg: Colour,
    pub(crate) danger_hover: Colour,
    pub(crate) danger_pressed: Colour,
    pub(crate) danger_border: Option<Colour>,
    pub(crate) high_contrast: bool,
}

impl StatusBarPalette {
    fn from_theme(theme: ResolvedTheme) -> Self {
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        let dark = theme.theme_type.is_dark();
        let panel_hover = roles.hover().composite(roles.panel());
        let panel_pressed = roles.pressed().composite(roles.panel());
        let tint_pill = |ink: Colour, rest: f32, hover: f32, pressed: f32| {
            if high_contrast {
                (roles.panel(), panel_hover, panel_pressed)
            } else if dark {
                (
                    theme.tint_fill(ink, rest),
                    theme.tint_fill(ink, hover),
                    theme.tint_fill(ink, pressed),
                )
            } else {
                (
                    theme.tint_fill(ink, rest).composite(roles.panel()),
                    theme.tint_fill(ink, hover).composite(roles.panel()),
                    theme.tint_fill(ink, pressed).composite(roles.panel()),
                )
            }
        };
        let (warning_bg, warning_hover, warning_pressed) = if dark {
            tint_pill(roles.warning(), 0.14, 0.20, 0.26)
        } else {
            tint_pill(roles.warning(), 0.11, 0.15, 0.19)
        };
        let (danger_bg, danger_hover, danger_pressed) = if dark {
            tint_pill(roles.danger(), 0.14, 0.20, 0.26)
        } else {
            tint_pill(roles.danger(), 0.10, 0.15, 0.20)
        };
        Self {
            divider: if high_contrast {
                roles.line()
            } else {
                with_opacity(roles.line(), 0.78)
            },
            hover: roles.hover(),
            pressed: roles.pressed(),
            warning_bg,
            warning_hover,
            warning_pressed,
            warning_border: high_contrast.then(|| roles.warning()),
            danger_bg,
            danger_hover,
            danger_pressed,
            danger_border: high_contrast.then(|| roles.danger()),
            high_contrast,
        }
    }
}

fn status_divider(colour: Colour) -> Div {
    div()
        .flex_none()
        .w(px(1.0))
        .h(px(STATUS_DIVIDER_HEIGHT))
        .bg(colour_to_rgba(colour))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RightStatusGroup {
    Geometry,
    Timing,
    MediaFile,
    Other,
}

fn right_group(id: &str) -> RightStatusGroup {
    match id {
        "video_zoom" | "video_resolution" | "subtitles_resolution" => RightStatusGroup::Geometry,
        "frames_per_second" | "video_duration" => RightStatusGroup::Timing,
        "video_name" => RightStatusGroup::MediaFile,
        _ => RightStatusGroup::Other,
    }
}

fn right_rank(id: &str) -> usize {
    match id {
        "video_zoom" => 0,
        "video_resolution" => 1,
        "subtitles_resolution" => 2,
        "frames_per_second" => 3,
        "video_duration" => 4,
        "video_name" => 5,
        _ => 6,
    }
}

const REVIEW_RANK: usize = 3;

fn left_rank(id: &str) -> usize {
    match id {
        "plugins_working" => 0,
        "selection" => 1,
        "save" => 2,
        _ => 4,
    }
}

fn review_field(
    text: Option<SharedString>,
    muted: gpui::Rgba,
    ink: gpui::Rgba,
    palette: StatusBarPalette,
) -> Option<gpui::Stateful<gpui::Div>> {
    let text = text?;
    let hover_bg = colour_to_rgba(palette.hover);
    let pressed_bg = colour_to_rgba(palette.pressed);
    Some(
        div()
            .id("hikari-status-review")
            .a11y_button(text.clone())
            .px(px(STATUS_PILL_PADDING_X))
            .py(px(STATUS_PILL_PADDING_Y))
            .rounded(px(ThemeMetrics::RADIUS))
            .font_features(tabular_figures())
            .text_color(muted)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(ink))
            .active(move |s| s.bg(pressed_bg).text_color(ink))
            .on_click(|_, _, cx| {
                crate::panel::show_panel("Review", cx);
            })
            .child(text),
    )
}

fn plugin_field(
    ix: usize,
    item: &PluginStatusItem,
    roles: Roles,
    palette: StatusBarPalette,
    dir: LayoutDirection,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<gpui::Div> {
    let (ink, base_bg, hover_bg, pressed_bg, tone_border) = match item.tone {
        PluginStatusTone::Normal => (
            roles.text(),
            None,
            colour_to_rgba(palette.hover),
            colour_to_rgba(palette.pressed),
            None,
        ),
        PluginStatusTone::Warning => (
            roles.warning(),
            Some(colour_to_rgba(palette.warning_bg)),
            colour_to_rgba(palette.warning_hover),
            colour_to_rgba(palette.warning_pressed),
            palette.warning_border.map(colour_to_rgba),
        ),
        PluginStatusTone::Danger => (
            roles.danger(),
            Some(colour_to_rgba(palette.danger_bg)),
            colour_to_rgba(palette.danger_hover),
            colour_to_rgba(palette.danger_pressed),
            palette.danger_border.map(colour_to_rgba),
        ),
    };
    let radius = px(ThemeMetrics::RADIUS);
    let name = if item.text.is_empty() {
        item.title.clone()
    } else {
        SharedString::from(format!("{}: {}", item.title, item.text))
    };
    let tooltip = (!item.tooltip.is_empty())
        .then(|| SharedString::from(format!("{}: {}", item.plugin_name, item.tooltip)));
    let icon = item
        .icon
        .as_ref()
        .and_then(|icon| icon_element(icon, 14.0, ink, false, window, cx));
    let id = ElementId::from(("hikari-status-plugin", ix));
    let field = div()
        .id(id.clone())
        .relative()
        .aria_description(item.tooltip.clone())
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(4.0))
        .px(px(STATUS_PILL_PADDING_X))
        .py(px(STATUS_PILL_PADDING_Y))
        .rounded(radius)
        .font_features(tabular_figures())
        .text_color(colour_to_rgba(ink))
        .when_some(base_bg, |d, bg| d.bg(bg))
        .when_some(tone_border, |d, b| d.border_1().border_color(b))
        .children(icon)
        .when(!item.text.is_empty(), |d| d.child(item.text.clone()));
    let field = match item.command.clone() {
        None => field
            .a11y_static_text(name)
            .when(tooltip.is_some(), |d| d.hover(move |s| s.bg(hover_bg))),
        Some(command) => {
            let focus = control_focus(&id, None, true, window, cx);
            let focused = tab_focused(&focus, window, cx);
            field
                .a11y_button(name)
                .track_focus(&focus)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(pressed_bg))
                .when(focused, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .border_1()
                            .border_color(colour_to_rgba(roles.focus())),
                    )
                })
                .on_click(move |_, window, cx| {
                    let started_by = serde_json::json!({"via": "status"});
                    let _ =
                        CommandRegistry::dispatch_global(&command, &started_by, Some(window), cx);
                })
        }
    };
    with_tooltip(field, tooltip)
}

fn label_key(id: &str) -> Option<&'static str> {
    Some(match id {
        "video_zoom" => "status-bar-zoom",
        "video_resolution" => "status-bar-video",
        "subtitles_resolution" => "status-bar-subtitles",
        "frames_per_second" => "status-bar-fps",
        "video_duration" => "status-bar-length",
        _ => return None,
    })
}

fn labelled_parts(i18n: &I18n, id: &str, text: &str) -> Option<(String, String, String)> {
    let key = label_key(id)?;
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(LABEL_SENTINEL));
    let pattern = i18n
        .format(key, &args)
        .replace(['\u{2068}', '\u{2069}'], "");
    let (prefix, suffix) = pattern.split_once(LABEL_SENTINEL)?;
    let text = text.replace(['\u{2068}', '\u{2069}'], "");
    let value = text.strip_prefix(prefix)?.strip_suffix(suffix)?;
    Some((
        prefix.trim().to_owned(),
        value.to_owned(),
        suffix.trim().to_owned(),
    ))
}

impl Render for StatusBarHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_i18n_sub(cx);
        self.refresh_i18n(cx);
        let dir = self.i18n.read(cx).direction();
        let theme = active_theme(cx);
        let roles = theme.roles;
        let palette = StatusBarPalette::from_theme(theme);
        let bg = colour_to_rgba(roles.background());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let warning = colour_to_rgba(roles.warning());
        let accent = colour_to_rgba(roles.accent());
        let control = colour_to_rgba(roles.control());
        let hover_bg = colour_to_rgba(palette.hover);
        let pressed_bg = colour_to_rgba(palette.pressed);
        let radius = px(ThemeMetrics::RADIUS);

        let mut left = div()
            .flex()
            .flex_row_for(dir)
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .gap(px(STATUS_GROUP_GAP));
        let mut right = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .h_full()
            .gap(px(STATUS_GROUP_GAP));

        let mut has_left_group = false;
        if !self.actions.is_empty() || !self.working.is_empty() {
            let mut action_group = div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .h_full()
                .gap(px(STATUS_ITEM_GAP));
            for (index, it) in self.actions.iter().enumerate() {
                action_group = action_group.child(status_action(index, it, dir, palette, cx));
            }
            if !self.working.is_empty() {
                action_group = action_group.child(self.working_field(dir, palette, window, cx));
            }
            left = left.child(action_group);
            has_left_group = true;
        }
        let working_popover = self.working_open.then(|| self.working_popover(dir, cx));

        let runtime = self.i18n.read(cx).runtime();
        let mut left_segments: Vec<(usize, &StatusSegment)> = Vec::new();
        let mut right_segments: Vec<(usize, &StatusSegment)> = Vec::new();
        for (idx, seg) in self.segments.iter().enumerate() {
            if self.hidden_items.contains(&seg.id) {
                continue;
            }
            match seg.alignment {
                StatusAlignment::Left => left_segments.push((idx, seg)),
                StatusAlignment::Right => right_segments.push((idx, seg)),
            }
        }
        left_segments.sort_by_key(|(idx, seg)| (left_rank(&seg.id), *idx));
        let review_text = (self.review_waiting > 0).then(|| {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(self.review_waiting as i64));
            SharedString::from(runtime.format("status-bar-ai-changes-to-review", &args))
        });
        if !left_segments.is_empty() || review_text.is_some() {
            if has_left_group {
                left = left.child(status_divider(palette.divider));
            }
            let mut doc_group = div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(STATUS_ITEM_GAP));
            let mut review_placed = false;
            for (idx, seg) in left_segments {
                if !review_placed && left_rank(&seg.id) > REVIEW_RANK {
                    doc_group =
                        doc_group.children(review_field(review_text.clone(), muted, text, palette));
                    review_placed = true;
                }
                let selection = seg.id == "selection";
                let seg_hover = colour_to_rgba(if seg.warning {
                    palette.warning_hover
                } else {
                    palette.hover
                });
                let mut pill = div()
                    .id(("hikari-status-seg", idx))
                    .a11y_static_text(seg.text.clone())
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .px(px(STATUS_PILL_PADDING_X))
                    .py(px(STATUS_PILL_PADDING_Y))
                    .rounded(radius)
                    .font_features(tabular_figures())
                    .when(selection, |d| d.font_weight(FontWeight::MEDIUM))
                    .when(seg.warning, |d| {
                        d.bg(colour_to_rgba(palette.warning_bg))
                            .when_some(palette.warning_border, |d, b| {
                                d.border_1().border_color(colour_to_rgba(b))
                            })
                    })
                    .when(seg.tooltip.is_some() || seg.warning, |d| {
                        d.hover(move |s| s.bg(seg_hover))
                    })
                    .text_color(if seg.warning {
                        warning
                    } else if selection {
                        text
                    } else {
                        muted
                    });
                if seg.warning {
                    pill = pill.child(icon_shape("notice-warning", 14.0, cx).text_color(warning));
                }
                pill = pill.child(seg.text.clone());
                doc_group = doc_group.child(with_tooltip(pill, seg.tooltip.clone()));
            }
            if !review_placed {
                doc_group = doc_group.children(review_field(review_text, muted, text, palette));
            }
            left = left.child(doc_group);
            has_left_group = true;
        }
        if !self.status_text.is_empty() {
            if has_left_group {
                left = left.child(status_divider(palette.divider));
            }
            left = left.child(
                div()
                    .id("hikari-status-text")
                    .a11y_static_text(self.status_text.clone())
                    .flex_1()
                    .min_w_0()
                    .px(px(STATUS_PILL_PADDING_X))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_features(tabular_figures())
                    .text_color(muted)
                    .child(self.status_text.clone()),
            );
            has_left_group = true;
        }

        right_segments.sort_by_key(|(idx, seg)| (right_rank(&seg.id), *idx));
        let mut has_right_group = false;
        let mut current_group_kind: Option<RightStatusGroup> = None;
        let mut current_group: Option<Div> = None;
        for (idx, seg) in right_segments {
            let group_kind = right_group(&seg.id);
            if current_group_kind != Some(group_kind) {
                if let Some(group) = current_group.take() {
                    if has_right_group {
                        right = right.child(status_divider(palette.divider));
                    }
                    right = right.child(group);
                    has_right_group = true;
                }
                current_group_kind = Some(group_kind);
                current_group = Some(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(STATUS_ITEM_GAP)),
                );
            }
            let colour = if seg.warning { warning } else { muted };
            let is_video_name = seg.id == "video_name";
            let item_hover = colour_to_rgba(if seg.warning {
                palette.warning_hover
            } else {
                palette.hover
            });
            let mut item = div()
                .id(("hikari-status-seg", idx))
                .a11y_static_text(seg.text.clone())
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(4.0))
                .px(px(STATUS_PILL_PADDING_X))
                .py(px(STATUS_PILL_PADDING_Y))
                .rounded(radius)
                .when(!is_video_name, |d| d.font_features(tabular_figures()))
                .when(seg.warning, |d| {
                    d.bg(colour_to_rgba(palette.warning_bg))
                        .when_some(palette.warning_border, |d, b| {
                            d.border_1().border_color(colour_to_rgba(b))
                        })
                })
                .when(seg.tooltip.is_some() || seg.warning, |d| {
                    d.hover(move |s| s.bg(item_hover))
                });
            if seg.warning {
                item = item.child(icon_shape("notice-warning", 14.0, cx).text_color(warning));
            }
            item = match labelled_parts(runtime, &seg.id, &seg.text) {
                Some((prefix, value, suffix)) => item
                    .when(!prefix.is_empty(), |d| {
                        d.child(div().text_color(colour).child(prefix))
                    })
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if seg.warning { warning } else { text })
                            .child(value),
                    )
                    .when(!suffix.is_empty(), |d| {
                        d.child(div().text_color(colour).child(suffix))
                    }),
                None if is_video_name => item.text_color(colour).child(
                    div()
                        .max_w(px(260.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(seg.text.clone()),
                ),
                None => item.text_color(colour).child(seg.text.clone()),
            };
            if let Some(group) = current_group.as_mut() {
                *group =
                    std::mem::replace(group, div()).child(with_tooltip(item, seg.tooltip.clone()));
            }
        }
        if let Some(group) = current_group {
            if has_right_group {
                right = right.child(status_divider(palette.divider));
            }
            right = right.child(group);
            has_right_group = true;
        }
        let visible_plugins: Vec<&PluginStatusItem> = self
            .plugin_items
            .iter()
            .filter(|item| item.visible && !self.hidden_items.contains(&item.key))
            .collect();
        if !visible_plugins.is_empty() {
            if has_right_group {
                right = right.child(status_divider(palette.divider));
            }
            let mut row = div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(STATUS_ITEM_GAP));
            for (ix, item) in visible_plugins.into_iter().enumerate() {
                row = row.child(plugin_field(ix, item, roles, palette, dir, window, cx));
            }
            right = right.child(row);
        }

        if let Some(slot) = &self.progress {
            if has_left_group {
                left = left.child(status_divider(palette.divider));
            }
            let stop_label = self.cached_stop_label.clone();
            let fill_px = px(slot.fraction.unwrap_or(0.35) * 96.0);
            let mut bar_track = div()
                .id("hikari-status-progress")
                .role(accesskit::Role::ProgressIndicator)
                .aria_label(slot.label.clone())
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(1.0)
                .flex()
                .flex_row_for(dir)
                .w(px(96.0))
                .h(px(6.0))
                .rounded(px(3.0))
                .bg(control)
                .overflow_hidden()
                .child(div().h_full().w(fill_px).bg(accent));
            if let Some(frac) = slot.fraction {
                bar_track = bar_track.aria_numeric_value(f64::from(frac));
            }
            let mut progress_box = div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(ThemeMetrics::SPACING[1]))
                .child(
                    div()
                        .font_features(tabular_figures())
                        .text_color(text)
                        .child(slot.label.clone()),
                )
                .child(bar_track);
            if slot.cancellable && !slot.cancelled {
                progress_box = progress_box.child(
                    div()
                        .id("hikari-status-stop")
                        .a11y_button(stop_label.clone())
                        .px(px(STATUS_PILL_PADDING_X))
                        .py(px(STATUS_PILL_PADDING_Y))
                        .rounded(radius)
                        .font_weight(FontWeight::MEDIUM)
                        .when(palette.high_contrast, |d| d.border_1().border_color(border))
                        .text_color(text)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .active(move |s| s.bg(pressed_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                this.cancel_active_progress(cx);
                            }),
                        )
                        .child(stop_label),
                );
            }
            left = left.child(progress_box);
        }

        let status_bar_label = self.i18n.read(cx).get("status-bar-status-bar").into_owned();

        div()
            .id("hikari-status-bar")
            .role(accesskit::Role::Status)
            .aria_label(status_bar_label)
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .h(px(status_bar_height(cx)))
            .w_full()
            .px(px(STATUS_MARGIN))
            .gap(px(STATUS_GROUP_GAP))
            .bg(bg)
            .border_t_1()
            .border_color(border)
            .type_role(TypeRole::CAPTION, cx)
            .text_color(text)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_plugin_items_menu(event.position, window, cx);
                }),
            )
            .child(left)
            .child(right)
            .children(working_popover)
    }
}

#[cfg(test)]
mod tests {
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

    use super::{
        RightStatusGroup, StatusBarController, StatusBarField, StatusBarInputs, StatusBarPalette,
        right_group, right_rank,
    };

    #[test]
    fn duration_uses_dot_milliseconds_and_zoom_rounds_exact_percentages() {
        for (duration_ms, expected_duration, zoom_percent, expected_zoom) in [
            (90_090, "00:01:30.090", 0.29, "29"),
            (3_723_005, "01:02:03.005", 0.57, "57"),
            (0, "00:00:00.000", 1.14, "114"),
            (-500, "00:00:00.000", 1.0, "100"),
        ] {
            let fields = StatusBarController::fields_for(&StatusBarInputs {
                video: true,
                frame_width: 1920,
                frame_height: 1080,
                zoom_percent,
                duration_ms,
                ..StatusBarInputs::default()
            });
            assert_eq!(fields.get(StatusBarField::VideoDuration), expected_duration);
            assert_eq!(fields.get(StatusBarField::VideoZoom), expected_zoom);
        }
    }

    #[test]
    fn warning_and_danger_pills_keep_aa_contrast_across_all_builtin_themes() {
        for builtin in BuiltinTheme::ALL {
            let theme = builtin_resolved(builtin, &ThemePicks::default());
            let palette = StatusBarPalette::from_theme(theme);
            let bar_bg = theme.roles.background();

            for (label, bg) in [
                ("warning rest", palette.warning_bg),
                ("warning hover", palette.warning_hover),
                ("warning pressed", palette.warning_pressed),
            ] {
                let surface = bg.composite(bar_bg);
                let ratio = theme.roles.warning().contrast_ratio(surface);
                assert!(
                    ratio >= 4.5,
                    "{builtin:?} {label} contrast {ratio:.2} < 4.5"
                );
            }
            for (label, bg) in [
                ("danger rest", palette.danger_bg),
                ("danger hover", palette.danger_hover),
                ("danger pressed", palette.danger_pressed),
            ] {
                let surface = bg.composite(bar_bg);
                let ratio = theme.roles.danger().contrast_ratio(surface);
                assert!(
                    ratio >= 4.5,
                    "{builtin:?} {label} contrast {ratio:.2} < 4.5"
                );
            }
            assert_eq!(
                palette.warning_border.is_some(),
                theme.theme_type.is_high_contrast(),
                "{builtin:?} high-contrast border"
            );
        }
    }

    #[test]
    fn right_status_groups_partition_ranked_fields_contiguously() {
        let ordered = [
            ("video_zoom", RightStatusGroup::Geometry),
            ("video_resolution", RightStatusGroup::Geometry),
            ("subtitles_resolution", RightStatusGroup::Geometry),
            ("frames_per_second", RightStatusGroup::Timing),
            ("video_duration", RightStatusGroup::Timing),
            ("video_name", RightStatusGroup::MediaFile),
            ("cps", RightStatusGroup::Other),
        ];
        let mut last_rank = 0;
        for (id, expected) in ordered {
            let rank = right_rank(id);
            assert!(rank >= last_rank, "{id} rank order");
            last_rank = rank;
            assert_eq!(right_group(id), expected, "{id}");
        }
    }
}
