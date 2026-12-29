use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Pixels, Point, Rems, Render, SharedString, Size, StyleRefinement,
    Styled as _, Subscription, Task, Window, canvas, div, prelude::FluentBuilder as _, px,
    relative, rems, size,
};
use gpui_component::input::{Enter as InputEnter, InputEvent, InputState, TextareaState};
use hikari_ai::agent_controller::{
    AgentController, AgentPickerText, AttachedDoc, OpenThreadView, ThreadListItem,
};
use hikari_ai::mentions::ContextAttachment;
use hikari_ai::model_picker::ModelPickerItem;
use hikari_ai::providers::ReasoningEffort;
use hikari_ai::swarm::SwarmCommand;
use hikari_ai::thread::{QueuedMessageMode, WorkflowMode};
use hikari_api::ClipStore;
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind};
use hikari_shell::{
    CommandRegistry, DialogWindowHandle, EmptyStateView, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, I18nEntity, I18nHandle, LastDirMemory, LayoutDirection,
    LocaleChanged, LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, SaveFileRequest,
    SettingsChanged, SettingsHandle, ToastHandle, ToastLevel, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_theme::{TypeRole, UiFontStyled};
use serde_json::Value;

use crate::direction::flow_row;
use crate::model_picker::{ModelPickerEvent, ModelPickerView, model_picker_texts};
use crate::{tr_cx, tr_fmt_cx};

mod action_dock;
mod answer;
mod batch_edit_card;
mod component;
mod composer;
mod controller_events;
mod diff_card;
mod header;
mod inspector;
mod items;
mod markdown;
mod menus;
mod popups;
mod rewind;
mod streaming_tail;
mod sub_agent;
mod swarm;
mod threads;
mod timeline;
mod visual_review;
mod workflows;

pub use action_dock::{
    ActionDockView, PendingActionEntry, collect_pending_actions, is_pending_action_item,
    pending_action_index_set,
};
pub use batch_edit_card::{BatchEditMode, BatchEditSpec, parse_batch_edit_item};
pub use composer::ComposerView;
pub use diff_card::{ChangeCardState, compute_word_diff_runs, word_diff_styled_text};
pub use header::PanelHeaderView;
pub use inspector::StudioInspectorView;
pub use items::{about_name, git_question};
pub use markdown::{
    InlineSpan, MarkdownBlock, parse_inlines, parse_line_pill_at, parse_markdown,
    parse_timestamp_at,
};
pub use rewind::{
    DOUBLE_ESCAPE_WINDOW_MS, DoubleEscapeTracker, RestoreCheckpointCb, RestoreCheckpointOutcome,
    RestoreCheckpointRequest, RewindScope, restore_checkpoint_via_review_hub,
};
pub use streaming_tail::StreamingTailView;
pub use swarm::{
    BibleFilter, HonyaBibleDrawerState, HonyaLockCb, OutcomeStage, OutcomeWorkGroup, QaFilter,
    SwarmBoardView, SwarmOverviewView, SwarmQaTimelineState, SwarmTab, classify_outcome_stage,
    format_scope_badge, format_timestamp_ms, group_workers_by_outcome, parse_swarm_model_value,
    swarm_run_state_label_id, worker_state_label_id,
};
pub use threads::{ThreadRailView, ThreadScope, ThreadStatusFilter};
pub use timeline::{TimelineRow, TimelineView, build_timeline_rows, is_groupable_read_tool};
pub use visual_review::{
    BurnedClipSpec, FrameSource, VISUAL_CACHE_MAX_BYTES, VISUAL_CACHE_MAX_ENTRIES,
    VISUAL_MAX_DIMENSION_PX, VISUAL_MAX_ENCODED_BASE64_BYTES, VisualCompareMode, VisualCompareSpec,
    VisualCompareState, VisualReviewCache, parse_burned_clip_item, parse_confined_clip_id,
    parse_visual_compare_item, validate_png_header,
};

use popups::PopupAnchors;

pub const PANEL_AGENT: &str = "Agent";
pub const CMD_SHOW_AI_AGENT: &str = "GLOBAL_SHOW_AI_AGENT";

pub const AGENT_HEADER_HEIGHT_PX: f32 = 30.0;
pub const AGENT_SEND_HEIGHT_PX: f32 = 24.0;
pub const AGENT_CHIP_HEIGHT_PX: f32 = 22.0;
pub const AGENT_CHIP_RADIUS_PX: f32 = 4.0;
pub const AGENT_COMPOSER_RADIUS_PX: f32 = 6.0;
pub const AGENT_COMPOSER_MAX_LINES: usize = 6;
pub const AGENT_COMPOSER_LINE_HEIGHT_PX: f32 = 18.0;
pub const AGENT_TIMELINE_MIN_HEIGHT_PX: f32 = 80.0;
pub const AGENT_CHIP_FOLD_THRESHOLD: usize = 3;
pub const COMPACT_MAX_WIDTH_PX: f32 = 480.0;
pub const STUDIO_MIN_WIDTH_PX: f32 = 840.0;
pub const SPLIT_RAIL_WIDTH_PX: f32 = 228.0;
pub const STUDIO_RAIL_WIDTH_PX: f32 = 240.0;
pub const STUDIO_INSPECTOR_WIDTH_PX: f32 = 260.0;
pub const STUDIO_CONVERSATION_MAX_WIDTH_PX: f32 = 760.0;
pub(super) const COMPOSER_TEXT_INSET: f32 = 8.0;
pub(super) const COMPOSER_LINE_HEIGHT: Rems = rems(1.25);
const EXPORT_TOAST_TTL: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PanelLayoutTier {
    #[default]
    Compact,
    Split,
    Studio,
}

impl PanelLayoutTier {
    pub fn from_width(width: Pixels) -> Self {
        let w: f32 = width.into();
        if w >= STUDIO_MIN_WIDTH_PX {
            Self::Studio
        } else if w >= COMPACT_MAX_WIDTH_PX {
            Self::Split
        } else {
            Self::Compact
        }
    }
}

fn streaming_tail_height(panel_height: f32) -> f32 {
    if panel_height <= 0.0 {
        96.0
    } else {
        (panel_height - 180.0).clamp(56.0, 128.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposerMetrics {
    pub field_height: f32,
    pub max_field_height: f32,
    pub implicit_height: f32,
    pub scrolls: bool,
    pub timeline_height: f32,
}

pub fn compute_composer_metrics(
    text: &str,
    panel_height: f32,
    chrome_height: f32,
) -> ComposerMetrics {
    let line_count = text.split('\n').count().max(1);
    let implicit_height = (line_count as f32) * AGENT_COMPOSER_LINE_HEIGHT_PX + 8.0;
    let six_lines = (AGENT_COMPOSER_MAX_LINES as f32) * AGENT_COMPOSER_LINE_HEIGHT_PX + 8.0;
    let available_for_field = (panel_height - chrome_height - AGENT_TIMELINE_MIN_HEIGHT_PX)
        .max(AGENT_COMPOSER_LINE_HEIGHT_PX + 8.0);
    let max_field_height = six_lines.min(available_for_field);
    let field_height = implicit_height.min(max_field_height);
    let timeline_height =
        (panel_height - chrome_height - field_height).max(AGENT_TIMELINE_MIN_HEIGHT_PX);
    ComposerMetrics {
        field_height,
        max_field_height,
        implicit_height,
        scrolls: implicit_height > field_height,
        timeline_height,
    }
}

pub fn visible_file_chips(attached: &[AttachedDoc]) -> (&[AttachedDoc], usize) {
    if attached.len() > AGENT_CHIP_FOLD_THRESHOLD {
        (&attached[..2], attached.len() - 2)
    } else {
        (attached, 0)
    }
}

pub fn compute_popup_rect_above(
    anchor: Bounds<Pixels>,
    menu_size: Size<Pixels>,
    container: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let margin = px(4.0);
    let min_x = container.origin.x + margin;
    let max_x = (container.origin.x + container.size.width - menu_size.width - margin).max(min_x);
    let x = anchor.origin.x.clamp(min_x, max_x);

    let above_y = anchor.origin.y - menu_size.height - margin;
    let min_y = container.origin.y + margin;
    let max_y = (container.origin.y + container.size.height - menu_size.height - margin).max(min_y);
    let y = if above_y >= min_y {
        above_y
    } else {
        above_y.clamp(min_y, max_y)
    };
    let clamped_w = menu_size
        .width
        .min((container.size.width - margin * 2.0).max(px(80.0)));
    let clamped_h = menu_size
        .height
        .min((container.size.height - margin * 2.0).max(px(60.0)));
    Bounds {
        origin: Point::new(x, y),
        size: Size::new(clamped_w, clamped_h),
    }
}

pub fn quiet_title_point_size(body_pt: f32) -> f32 {
    (body_pt * 12.0 / 13.0).max(8.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineAction {
    SeekVideoMs(i64),
    SelectGridLine {
        line_number: u32,
    },
    KeepChange {
        change_id: u64,
        document: Option<u64>,
    },
    UndoChange {
        change_id: u64,
        document: Option<u64>,
    },
    UndoBatchEdit {
        change_id: u64,
        document: Option<u64>,
    },
    OpenClip {
        clip_id: String,
        start_ms: Option<i64>,
        end_ms: Option<i64>,
    },
}

pub type TimelineActionCb = Arc<dyn Fn(TimelineAction, &mut App) -> bool + Send + Sync>;

pub struct AgentPanelRegistration {
    controller: AgentController,
    timeline_action: Option<TimelineActionCb>,
    restore_checkpoint: Option<RestoreCheckpointCb>,
    clip_store: Option<ClipStore>,
}

impl AgentPanelRegistration {
    pub fn new(controller: AgentController) -> Self {
        Self {
            controller,
            timeline_action: None,
            restore_checkpoint: None,
            clip_store: None,
        }
    }

    pub fn with_timeline_action(mut self, cb: TimelineActionCb) -> Self {
        self.timeline_action = Some(cb);
        self
    }

    pub fn with_restore_checkpoint(mut self, cb: RestoreCheckpointCb) -> Self {
        self.restore_checkpoint = Some(cb);
        self
    }

    pub fn with_clip_store(mut self, store: ClipStore) -> Self {
        self.clip_store = Some(store);
        self
    }
}

impl PanelRegistration for AgentPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_AGENT, "agent-agent");
        desc.icon = Some(Cow::Borrowed("ai-assistant"));
        desc.preferred_placement = DockPlacement::Right;
        desc.minimum_body_hint = size(px(300.0), px(240.0));
        desc.closable = true;
        desc.floatable = true;
        desc.allowed_in_sidebar = true;
        desc.toggle_command = Some(Cow::Borrowed(CMD_SHOW_AI_AGENT));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let controller = self.controller.clone();
        let timeline_action = self.timeline_action.clone();
        let restore_checkpoint = self.restore_checkpoint.clone();
        let clip_store = self.clip_store.clone();
        let entity = cx.new(|cx| {
            let mut panel = AgentPanelView::new(controller, window, cx);
            if let Some(cb) = timeline_action {
                panel.set_timeline_action(cb, cx);
            }
            if let Some(cb) = restore_checkpoint {
                panel.set_restore_checkpoint(cb, cx);
            }
            if let Some(store) = clip_store {
                panel.set_clip_store(store, cx);
            }
            panel
        });
        DockPanelEntry::new(meta, entity).with_self_cached(true)
    }
}

type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

pub struct AgentPanelView {
    focus_handle: FocusHandle,
    controller: AgentController,
    composer: Entity<TextareaState>,
    composer_placeholder: SharedString,
    header: Entity<PanelHeaderView>,
    thread_rail: Entity<ThreadRailView>,
    timeline: Entity<TimelineView>,
    streaming_tail: Entity<StreamingTailView>,
    action_dock: Entity<ActionDockView>,
    composer_view: Entity<ComposerView>,
    inspector: Entity<StudioInspectorView>,
    swarm_overview: Entity<SwarmOverviewView>,
    swarm_board: Entity<SwarmBoardView>,
    active_swarm_tab: SwarmTab,
    model_picker_swarm_worker: Option<(String, String)>,
    swarm_worker_model: Rc<RefCell<Option<String>>>,
    layout_tier: PanelLayoutTier,
    observed_tier: Rc<Cell<PanelLayoutTier>>,
    last_panel_width: Rc<Cell<f32>>,
    last_panel_height: Rc<Cell<f32>>,
    forced_studio: bool,
    compact_drawer_open: bool,
    side_rail_open: bool,
    inspector_open: bool,
    thread_search: Entity<InputState>,
    rename_thread_dialog: Option<(Entity<popups::RenameThreadDialogView>, DialogWindowHandle)>,
    create_group_dialog: Option<(Entity<popups::CreateGroupDialogView>, DialogWindowHandle)>,
    delete_thread_dialog: Option<(Entity<popups::DeleteThreadDialogView>, DialogWindowHandle)>,
    model_picker: Entity<ModelPickerView>,
    model_picker_refreshes: Cell<usize>,
    full_access_dialog: Option<(Entity<popups::FullAccessDialogView>, DialogWindowHandle)>,
    workflow_manager_dialog: Option<(
        Entity<workflows::WorkflowManagerDialogView>,
        DialogWindowHandle,
    )>,
    restore_checkpoint_cb: Option<RestoreCheckpointCb>,
    rewind_bar: Option<rewind::RewindBarState>,
    double_escape: DoubleEscapeTracker,
    clock: ClockFn,
    anchors: Rc<PopupAnchors>,
    _controller_events: Task<()>,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
    _field_subs: [Subscription; 4],
}

impl EventEmitter<PanelEvent> for AgentPanelView {}

impl Focusable for AgentPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for AgentPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_AGENT
    }
}

impl Panel for AgentPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr_cx(cx, "agent-agent")
    }
}

impl AgentPanelView {
    pub fn new(controller: AgentController, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| {
                cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                    this.notify_all_sub_views(cx);
                    cx.notify();
                })
            });
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings| {
                    cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                        if !event.is_only_about("audio.") {
                            this.notify_all_sub_views(cx);
                            this.model_picker.update(cx, |picker, cx| {
                                if picker.is_open() {
                                    picker.refresh(cx);
                                }
                            });
                            cx.notify();
                        }
                    })
                });
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, AGENT_COMPOSER_MAX_LINES)
                .submit_on_enter(true)
        });
        let thread_search = cx.new(|cx| InputState::new(window, cx));
        let anchors = Rc::new(PopupAnchors::default());
        let weak_self = cx.entity().downgrade();
        let focus_handle = cx.focus_handle();

        let header = cx.new(|_| {
            PanelHeaderView::new(
                weak_self.clone(),
                controller.clone(),
                Rc::clone(&anchors),
                PanelLayoutTier::Compact,
                false,
                false,
            )
        });
        let thread_rail = cx.new(|cx| {
            ThreadRailView::new(
                weak_self.clone(),
                controller.clone(),
                thread_search.clone(),
                window,
                cx,
            )
        });
        let timeline = cx.new(|cx| {
            TimelineView::new(
                weak_self.clone(),
                focus_handle.clone(),
                controller.clone(),
                Rc::clone(&anchors),
                None,
                window,
                cx,
            )
        });
        let streaming_tail = cx.new(|_| StreamingTailView::new());
        let action_dock =
            cx.new(|cx| ActionDockView::new(weak_self.clone(), controller.clone(), window, cx));
        let composer_view = cx.new(|_| {
            ComposerView::new(
                weak_self.clone(),
                controller.clone(),
                composer.clone(),
                Rc::clone(&anchors),
            )
        });
        let inspector = cx.new(|_| StudioInspectorView::new(weak_self.clone(), controller.clone()));
        let swarm_overview = cx.new(|cx| {
            SwarmOverviewView::new(
                weak_self,
                controller.clone(),
                PanelLayoutTier::Compact,
                window,
                cx,
            )
        });
        let swarm_board = cx.new(|cx| SwarmBoardView::new(controller.clone(), window, cx));

        let swarm_worker_model = Rc::new(RefCell::new(None::<String>));
        let model_picker = {
            let controller = controller.clone();
            let worker_model = Rc::clone(&swarm_worker_model);
            cx.new(|cx| {
                ModelPickerView::new(
                    Rc::new(move |filter, cx| {
                        let current = worker_model
                            .borrow()
                            .clone()
                            .unwrap_or_else(|| thread_model(&controller));
                        picker_items(&controller, &current, filter, cx)
                    }),
                    window,
                    cx,
                )
            })
        };
        let _field_subs = [
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                if !this.has_modal_dialog_open(cx) {
                    this.focus_field(window, cx);
                }
            }),
            cx.subscribe_in(&composer, window, Self::on_composer_event),
            cx.subscribe_in(&model_picker, window, Self::on_model_picker_event),
            cx.on_release(|this: &mut Self, cx| this.close_all_dialogs(cx)),
        ];
        let _controller_events = controller_events::follow(&controller, window, cx);
        Self {
            focus_handle,
            controller,
            composer,
            composer_placeholder: SharedString::default(),
            header,
            thread_rail,
            timeline,
            streaming_tail,
            action_dock,
            composer_view,
            inspector,
            swarm_overview,
            swarm_board,
            active_swarm_tab: SwarmTab::Thread,
            model_picker_swarm_worker: None,
            swarm_worker_model,
            layout_tier: PanelLayoutTier::Compact,
            observed_tier: Rc::new(Cell::new(PanelLayoutTier::Compact)),
            last_panel_width: Rc::new(Cell::new(0.0)),
            last_panel_height: Rc::new(Cell::new(0.0)),
            forced_studio: false,
            compact_drawer_open: false,
            side_rail_open: true,
            inspector_open: false,
            thread_search,
            rename_thread_dialog: None,
            create_group_dialog: None,
            delete_thread_dialog: None,
            model_picker,
            model_picker_refreshes: Cell::new(0),
            full_access_dialog: None,
            workflow_manager_dialog: None,
            restore_checkpoint_cb: None,
            rewind_bar: None,
            double_escape: DoubleEscapeTracker::default(),
            clock: Arc::new(rewind::default_clock_ms),
            anchors,
            _controller_events,
            _i18n_sub,
            _settings_sub,
            _field_subs,
        }
    }

    fn notify_all_sub_views(&self, cx: &mut Context<Self>) {
        self.header.update(cx, |_, cx| cx.notify());
        self.thread_rail
            .update(cx, |rail, cx| rail.sync_from_controller(cx));
        self.timeline.update(cx, |_, cx| cx.notify());
        self.streaming_tail.update(cx, |_, cx| cx.notify());
        self.action_dock
            .update(cx, |dock, cx| dock.notify_changed(cx));
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        self.inspector.update(cx, |_, cx| cx.notify());
        self.swarm_overview.update(cx, |_, cx| cx.notify());
        self.swarm_board.update(cx, |_, cx| cx.notify());
        if let Some((dialog, _)) = &self.workflow_manager_dialog {
            dialog.update(cx, |_, cx| cx.notify());
        }
    }

    fn has_modal_dialog_open(&self, cx: &App) -> bool {
        self.full_access_dialog
            .as_ref()
            .is_some_and(|(_, h)| h.is_open(cx))
            || self
                .delete_thread_dialog
                .as_ref()
                .is_some_and(|(_, h)| h.is_open(cx))
            || self
                .rename_thread_dialog
                .as_ref()
                .is_some_and(|(_, h)| h.is_open(cx))
            || self
                .create_group_dialog
                .as_ref()
                .is_some_and(|(_, h)| h.is_open(cx))
    }

    fn close_all_dialogs(&mut self, cx: &mut App) {
        if let Some((_, handle)) = self.workflow_manager_dialog.take() {
            handle.reject(cx);
        }
        if let Some((_, handle)) = self.full_access_dialog.take() {
            handle.reject(cx);
        }
        if let Some((_, handle)) = self.delete_thread_dialog.take() {
            handle.reject(cx);
        }
        if let Some((_, handle)) = self.rename_thread_dialog.take() {
            handle.reject(cx);
        }
        if let Some((_, handle)) = self.create_group_dialog.take() {
            handle.reject(cx);
        }
    }

    pub(super) fn sync_header(&self, cx: &mut Context<Self>) {
        let rail_open = self.is_threads_list_open();
        let tier = self.layout_tier;
        let inspector_open = self.inspector_open;
        self.header.update(cx, |header, cx| {
            header.sync_state(tier, rail_open, inspector_open, cx);
        });
        self.thread_rail.update(cx, |rail, cx| {
            rail.set_compact_drawer(tier == PanelLayoutTier::Compact, cx);
        });
    }

    fn apply_layout_tier(&mut self, tier: PanelLayoutTier, cx: &mut Context<Self>) {
        if self.layout_tier == tier {
            return;
        }
        self.layout_tier = tier;
        self.observed_tier.set(tier);
        if tier != PanelLayoutTier::Compact {
            self.compact_drawer_open = false;
        }
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        self.action_dock
            .update(cx, |dock, cx| dock.notify_changed(cx));
        self.swarm_overview
            .update(cx, |overview, cx| overview.set_layout_tier(tier, cx));
        self.sync_header(cx);
        cx.notify();
    }

    fn on_panel_resized(
        &mut self,
        next_tier: PanelLayoutTier,
        width_changed: bool,
        height_changed: bool,
        cx: &mut Context<Self>,
    ) {
        if self.layout_tier != next_tier {
            self.apply_layout_tier(next_tier, cx);
            return;
        }
        if width_changed {
            self.composer_view
                .update(cx, |composer, cx| composer.notify_changed(cx));
            self.action_dock
                .update(cx, |dock, cx| dock.notify_changed(cx));
        }
        if width_changed || height_changed {
            cx.notify();
        }
    }

    pub fn layout_tier(&self) -> PanelLayoutTier {
        self.layout_tier
    }

    pub fn set_center_overlay_mode(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.forced_studio == active {
            return;
        }
        self.forced_studio = active;
        let next = if active {
            PanelLayoutTier::Studio
        } else {
            PanelLayoutTier::from_width(px(self.last_panel_width.get()))
        };
        self.apply_layout_tier(next, cx);
    }

    pub fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.inspector_open = !self.inspector_open;
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        self.action_dock
            .update(cx, |dock, cx| dock.notify_changed(cx));
        self.sync_header(cx);
        cx.notify();
    }

    pub fn is_inspector_open(&self) -> bool {
        self.layout_tier == PanelLayoutTier::Studio && self.inspector_open
    }

    pub fn header_view(&self) -> &Entity<PanelHeaderView> {
        &self.header
    }

    pub fn thread_rail_view(&self) -> &Entity<ThreadRailView> {
        &self.thread_rail
    }

    pub fn timeline_view(&self) -> &Entity<TimelineView> {
        &self.timeline
    }

    pub fn streaming_tail_view(&self) -> &Entity<StreamingTailView> {
        &self.streaming_tail
    }

    pub fn action_dock_view(&self) -> &Entity<ActionDockView> {
        &self.action_dock
    }

    pub fn composer_sub_view(&self) -> &Entity<ComposerView> {
        &self.composer_view
    }

    pub fn inspector_view(&self) -> &Entity<StudioInspectorView> {
        &self.inspector
    }

    pub fn swarm_overview_view(&self) -> &Entity<SwarmOverviewView> {
        &self.swarm_overview
    }

    pub fn swarm_board_view(&self) -> &Entity<SwarmBoardView> {
        &self.swarm_board
    }

    pub fn has_active_swarm(&self) -> bool {
        self.controller.ready()
            && !self.in_sub_agent()
            && self.controller.active_swarm_snapshot().is_some()
    }

    pub fn active_swarm_tab(&self) -> SwarmTab {
        if self.has_active_swarm() {
            self.active_swarm_tab
        } else {
            SwarmTab::Thread
        }
    }

    pub fn set_swarm_tab(&mut self, tab: SwarmTab, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_active_swarm() && tab != SwarmTab::Thread {
            return;
        }
        if self.active_swarm_tab == tab {
            return;
        }
        self.active_swarm_tab = tab;
        self.sync_swarm_header(cx);
        cx.notify();
    }

    pub fn set_honya_lock_callback(&mut self, cb: HonyaLockCb, cx: &mut Context<Self>) {
        self.swarm_overview
            .update(cx, |view, _| view.set_honya_lock_callback(cb));
    }

    pub(super) fn sync_swarm_views(&mut self, cx: &mut Context<Self>) {
        let snap = self.controller.active_swarm_snapshot();
        let has_swarm = self.controller.ready() && !self.in_sub_agent() && snap.is_some();
        let board_count = if has_swarm {
            snap.as_ref().map_or(0, |s| s.board.len())
        } else {
            0
        };
        if !has_swarm && self.active_swarm_tab != SwarmTab::Thread {
            self.active_swarm_tab = SwarmTab::Thread;
        }
        self.swarm_overview
            .update(cx, |view, cx| view.sync_from_controller(cx));
        self.swarm_board
            .update(cx, |view, cx| view.sync_from_controller(cx));
        let presence_changed = self.header.update(cx, |header, cx| {
            header.sync_swarm(has_swarm, self.active_swarm_tab, board_count, cx)
        });
        if presence_changed {
            cx.notify();
        }
    }

    fn sync_swarm_header(&self, cx: &mut Context<Self>) {
        let snap = self.controller.active_swarm_snapshot();
        let has_swarm = self.controller.ready() && !self.in_sub_agent() && snap.is_some();
        let board_count = if has_swarm {
            snap.as_ref().map_or(0, |s| s.board.len())
        } else {
            0
        };
        self.header.update(cx, |header, cx| {
            header.sync_swarm(has_swarm, self.active_swarm_tab, board_count, cx);
        });
    }

    pub(super) fn open_swarm_worker_model_picker(
        &mut self,
        swarm_id: String,
        worker: String,
        anchor: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_mention_popover(cx);
        let worker_model = self
            .controller
            .active_swarm_snapshot()
            .and_then(|snap| snap.workers.into_iter().find(|w| w.name == worker))
            .map(|w| format!("{}\t{}", w.model.provider_id, w.model.model));
        self.swarm_worker_model.replace(worker_model);
        self.model_picker_swarm_worker = Some((swarm_id, worker));
        for agent in self.controller.agents() {
            self.controller.load_agent_models(&agent.agent);
        }
        let panel = self.anchors.panel.get();
        let button = if anchor.size.width > px(0.0) {
            anchor
        } else {
            self.anchors.model.get()
        };
        self.model_picker.update(cx, |picker, cx| {
            picker.set_takes_effort(false, cx);
            picker.open_at(button, panel, window, cx);
        });
        self.refresh_model_picker(cx);
    }

    pub(super) fn steer_swarm_worker(
        &mut self,
        worker: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_swarm_tab = SwarmTab::Board;
        self.sync_swarm_header(cx);
        self.swarm_board.update(cx, |board, cx| {
            board.set_steer_target(Some(worker), window, cx);
        });
        cx.notify();
    }

    pub(super) fn inspect_swarm_worker(
        &mut self,
        worker: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_swarm_tab = SwarmTab::Board;
        self.sync_swarm_header(cx);
        self.swarm_board.update(cx, |board, cx| {
            board.set_worker_filter(Some(worker.clone()), cx);
            board.set_steer_target(Some(worker), window, cx);
        });
        cx.notify();
    }

    pub fn model_picker_refresh_count(&self) -> usize {
        self.model_picker_refreshes.get()
    }

    /// Shows "Restore checkpoint" under user messages and invokes `cb` when restoring a turn.
    pub fn set_restore_checkpoint(&mut self, cb: RestoreCheckpointCb, cx: &mut Context<Self>) {
        self.restore_checkpoint_cb = Some(cb);
        self.timeline.update(cx, |tv, cx| {
            tv.set_has_restore_checkpoint(true);
            cx.notify();
        });
    }

    pub fn has_restore_checkpoint(&self) -> bool {
        self.restore_checkpoint_cb.is_some()
    }

    pub fn set_clip_store(&mut self, store: ClipStore, cx: &mut Context<Self>) {
        self.timeline.update(cx, |tv, _| tv.set_clip_store(store));
    }

    pub fn set_clock(&mut self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) {
        self.clock = clock;
    }

    /// Wires clickable timeline domain pills (`04:12.40` seek, `L142` select line) to the host app.
    pub fn set_timeline_action(&mut self, cb: TimelineActionCb, cx: &mut Context<Self>) {
        self.timeline
            .update(cx, |tv, _| tv.set_timeline_action(cb.clone()));
        self.swarm_overview
            .update(cx, |view, _| view.set_timeline_action(cb.clone()));
        self.swarm_board
            .update(cx, |view, _| view.set_timeline_action(cb));
    }

    pub fn controller(&self) -> &AgentController {
        &self.controller
    }

    pub fn on(&self) -> bool {
        self.controller.on()
    }

    pub fn thread(&self) -> Option<OpenThreadView> {
        self.controller.thread()
    }

    pub fn threads(&self) -> Vec<ThreadListItem> {
        self.controller.threads()
    }

    pub fn filtered_threads(&self, cx: &App) -> Vec<ThreadListItem> {
        self.thread_rail.read(cx).filtered_threads()
    }

    pub fn items(&self) -> Vec<Value> {
        self.controller.items()
    }

    pub(super) fn start_new_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_view
            .update(cx, |view, cx| view.clear_draft_state(cx));
        self.controller.new_thread();
        self.compact_drawer_open = false;
        self.sync_header(cx);
        self.focus_composer(window, cx);
    }

    pub(super) fn detach_document(
        &mut self,
        doc_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_composer(window, cx);
        self.controller.detach(doc_id);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn set_composer_text(
        &self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |composer, cx| {
            let end = text.len();
            composer.set_value(text, window, cx);
            composer.set_selected_range(end..end, cx);
        });
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    fn on_composer_event(
        &mut self,
        composer: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.timeline.update(cx, |tv, _| tv.blur_answer());
                let typed = composer.read(cx).value().to_string();
                if typed == "/" {
                    self.composer_view
                        .update(cx, |view, cx| view.close_mention_popover(cx));
                    self.open_slash_menu(window, cx);
                } else {
                    let cursor = composer.read(cx).selected_range().end;
                    self.composer_view.update(cx, |view, cx| {
                        view.sync_mention_trigger(&typed, cursor, cx);
                    });
                }
                self.composer_view
                    .update(cx, |view, cx| view.notify_changed(cx));
            }
            InputEvent::Focus => {
                self.timeline.update(cx, |tv, _| tv.blur_answer());
                self.composer_view.update(cx, |_, cx| cx.notify());
            }
            InputEvent::PressEnter { shift: false, .. } => {
                let has_mention_choice = {
                    let view = self.composer_view.read(cx);
                    view.is_mention_popover_open() && !view.mention_candidates().is_empty()
                };
                if has_mention_choice {
                    self.composer_view
                        .update(cx, |view, cx| view.accept_selected_mention(window, cx));
                } else {
                    self.composer_view
                        .update(cx, |view, cx| view.close_mention_popover(cx));
                    self.send_composer(window, cx);
                }
            }
            InputEvent::Blur => {
                self.composer_view.update(cx, |view, cx| {
                    view.close_mention_popover(cx);
                    cx.notify();
                });
            }
            InputEvent::PressEnter { .. } => {
                self.composer_view.update(cx, |_, cx| cx.notify());
            }
        }
        cx.notify();
    }

    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let now_ms = (self.clock)();
        self.handle_escape_at(now_ms, window, cx)
    }

    pub fn handle_escape_at(
        &mut self,
        now_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.close_rewind_bar(window, cx) {
            return true;
        }
        if self
            .composer_view
            .update(cx, |view, cx| view.close_mention_popover(cx))
        {
            self.double_escape.reset();
            cx.notify();
            return true;
        }
        if self.is_workflow_manager_open(cx) {
            self.close_workflow_manager(window, cx);
            self.double_escape.reset();
            return true;
        }
        if self.dismiss_open_modal_dialog(cx)
            || self
                .action_dock
                .update(cx, |dock, cx| dock.cancel_reply(cx))
            || self.timeline.update(cx, |tv, cx| tv.cancel_reply(cx))
        {
            self.double_escape.reset();
            self.focus_panel(window, cx);
            return true;
        }
        if self
            .timeline
            .update(cx, |tv, cx| tv.close_answer_popups(cx))
        {
            self.double_escape.reset();
            return true;
        }
        if self.layout_tier == PanelLayoutTier::Compact && self.compact_drawer_open {
            self.double_escape.reset();
            if self.thread_search.read(cx).value().is_empty() {
                self.close_compact_drawer(window, cx);
            } else {
                self.thread_rail
                    .update(cx, |rail, cx| rail.clear_search(window, cx));
            }
            return true;
        }
        if self.composer_focused(window, cx) && self.controller.thread().is_some_and(|t| t.running)
        {
            self.double_escape.reset();
            self.controller.stop();
            return true;
        }
        if self.in_sub_agent() {
            self.double_escape.reset();
            self.show_parent_thread(window, cx);
            return true;
        }
        let panel_or_composer_focused =
            self.composer_focused(window, cx) || self.focus_handle.contains_focused(window, cx);
        let composer_empty = self.composer.read(cx).value().trim().is_empty();
        if panel_or_composer_focused
            && composer_empty
            && !self.controller.thread().is_some_and(|t| t.running)
            && self.double_escape.record_press(now_ms)
        {
            return self.open_rewind_bar_for_latest(window, cx);
        }
        false
    }

    fn focus_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on() || !self.controller.ready() {
            return;
        }
        if self.in_sub_agent() && !self.compact_drawer_open {
            return;
        }
        let field = if self.layout_tier == PanelLayoutTier::Compact && self.compact_drawer_open {
            self.thread_rail.read(cx).search_focus_handle(cx)
        } else {
            self.composer.read(cx).focus_handle(cx)
        };
        window.focus(&field, cx);
    }

    pub fn toggle_threads_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout_tier == PanelLayoutTier::Compact {
            self.compact_drawer_open = !self.compact_drawer_open;
        } else {
            self.side_rail_open = !self.side_rail_open;
            self.composer_view
                .update(cx, |composer, cx| composer.notify_changed(cx));
            self.action_dock
                .update(cx, |dock, cx| dock.notify_changed(cx));
        }
        self.sync_header(cx);
        self.focus_panel(window, cx);
    }

    pub(super) fn close_compact_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.compact_drawer_open {
            self.compact_drawer_open = false;
            self.sync_header(cx);
            self.focus_panel(window, cx);
        }
    }

    pub fn is_threads_list_open(&self) -> bool {
        if self.layout_tier == PanelLayoutTier::Compact {
            self.compact_drawer_open
        } else {
            self.side_rail_open
        }
    }

    fn dismiss_open_modal_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let mut closed = false;
        if let Some((_, handle)) = self.full_access_dialog.take()
            && handle.is_open(cx)
        {
            handle.reject(cx);
            closed = true;
        }
        if let Some((_, handle)) = self.rename_thread_dialog.take()
            && handle.is_open(cx)
        {
            handle.reject(cx);
            closed = true;
        }
        if let Some((_, handle)) = self.create_group_dialog.take()
            && handle.is_open(cx)
        {
            handle.reject(cx);
            closed = true;
        }
        if let Some((_, handle)) = self.delete_thread_dialog.take()
            && handle.is_open(cx)
        {
            handle.reject(cx);
            closed = true;
        }
        closed
    }

    pub(super) fn start_rename(
        &mut self,
        thread_id: &str,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_rename_thread_dialog(thread_id, current_title, window, cx);
    }

    pub(super) fn apply_rename_thread(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        self.controller.rename(id, title);
        self.thread_rail
            .update(cx, |rail, cx| rail.sync_from_controller(cx));
        cx.notify();
    }

    pub(super) fn start_create_group_for_thread(
        &mut self,
        thread_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_create_group_dialog(thread_id, window, cx);
    }

    pub(super) fn apply_create_group(
        &mut self,
        thread_id: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let project = self.controller.active_project();
        if let Some(group) = self.controller.create_group(name, &project, None, true) {
            self.controller.assign_group(thread_id, Some(&group.id));
        }
        self.thread_rail
            .update(cx, |rail, cx| rail.sync_from_controller(cx));
        cx.notify();
    }

    pub fn request_delete_thread(
        &mut self,
        id: &str,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_delete_thread_dialog(id, title, window, cx);
    }

    pub(super) fn apply_delete_thread(&mut self, id: &str, cx: &mut Context<Self>) {
        self.controller.remove(id);
        self.thread_rail
            .update(cx, |rail, cx| rail.sync_from_controller(cx));
        cx.notify();
    }

    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((view, handle)) = self.delete_thread_dialog.take()
            && handle.is_open(cx)
        {
            let id = view.read(cx).thread_id().to_owned();
            self.apply_delete_thread(&id, cx);
            handle.accept(cx);
            return true;
        }
        false
    }

    pub(super) fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model_picker_swarm_worker = None;
        self.swarm_worker_model.replace(None);
        self.close_mention_popover(cx);
        for agent in self.controller.agents() {
            self.controller.load_agent_models(&agent.agent);
        }
        let (button, panel) = (self.anchors.model.get(), self.anchors.panel.get());
        let (effort, show_effort) = self
            .controller
            .thread()
            .map(|t| (t.reasoning_effort, t.supports_reasoning_effort))
            .unwrap_or((ReasoningEffort::Medium, false));
        self.model_picker.update(cx, |picker, cx| {
            picker.set_takes_effort(true, cx);
            picker.set_effort(effort, show_effort, cx);
            picker.open_at(button, panel, window, cx);
        });
        self.refresh_model_picker(cx);
    }

    pub(super) fn refresh_model_picker(&self, cx: &mut Context<Self>) {
        self.model_picker_refreshes
            .set(self.model_picker_refreshes.get() + 1);
        let busy = self.controller.agent_models_loading();
        let (effort, show_effort) = self
            .controller
            .thread()
            .map(|t| (t.reasoning_effort, t.supports_reasoning_effort))
            .unwrap_or((ReasoningEffort::Medium, false));
        self.model_picker.update(cx, |picker, cx| {
            picker.set_effort(effort, show_effort, cx);
            picker.set_busy(busy, cx);
            picker.refresh(cx);
        });
    }

    fn on_model_picker_event(
        &mut self,
        _: &Entity<ModelPickerView>,
        event: &ModelPickerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ModelPickerEvent::Chosen(value) => {
                if let Some((swarm_id, worker)) = self.model_picker_swarm_worker.take() {
                    if let Some(model) = parse_swarm_model_value(value) {
                        let _ = self.controller.send_swarm_command(
                            &swarm_id,
                            SwarmCommand::SwitchWorkerModel {
                                target: worker,
                                model,
                                reason: None,
                                resume: Some(true),
                            },
                        );
                    }
                    cx.notify();
                } else {
                    self.choose_model(value, cx);
                    self.focus_composer(window, cx);
                }
            }
            ModelPickerEvent::EffortChanged(effort) => {
                self.choose_reasoning_effort(*effort, cx);
            }
            ModelPickerEvent::ActionRequested { action, key } if action == "retry" => {
                self.controller.retry_agent_models(key);
            }
            ModelPickerEvent::ActionRequested { key, .. } => {
                let section = if key.starts_with("ai.agent.") {
                    "ai.externalAgents"
                } else if key.starts_with("ai.provider.") {
                    "ai.providers"
                } else {
                    "ai.models"
                };
                self.open_settings(section, window, cx);
            }
            ModelPickerEvent::Cancelled => {
                self.model_picker_swarm_worker = None;
            }
        }
    }

    pub fn current_mode(&self) -> String {
        self.controller
            .thread()
            .map(|t| t.mode)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "auto".to_owned())
    }

    pub fn current_workflow_mode(&self) -> WorkflowMode {
        self.controller
            .thread()
            .map(|t| t.workflow_mode)
            .unwrap_or(WorkflowMode::Edit)
    }

    pub fn choose_workflow_mode(
        &mut self,
        mode: WorkflowMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.controller.set_current_workflow_mode(mode);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        self.focus_composer(window, cx);
    }

    pub fn cycle_workflow_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.current_workflow_mode().next_offered();
        self.choose_workflow_mode(next, window, cx);
    }

    pub fn choose_reasoning_effort(&mut self, effort: ReasoningEffort, cx: &mut Context<Self>) {
        self.controller.set_reasoning_effort(effort);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn open_mention_popover(&mut self, cx: &mut Context<Self>) {
        self.composer_view
            .update(cx, |view, cx| view.open_mention_popover(cx));
        cx.notify();
    }

    pub(super) fn close_mention_popover(&mut self, cx: &mut Context<Self>) {
        if self
            .composer_view
            .update(cx, |view, cx| view.close_mention_popover(cx))
        {
            cx.notify();
        }
    }

    pub(super) fn accept_mention_at(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_view
            .update(cx, |view, cx| view.accept_mention_at(index, window, cx));
        cx.notify();
    }

    pub(super) fn remove_context_attachment(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_view
            .update(cx, |view, cx| view.remove_attachment(id, cx));
        self.focus_composer(window, cx);
    }

    pub(super) fn attach_dropped_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        self.composer_view
            .update(cx, |view, cx| view.attach_dropped_paths(paths, cx));
        cx.notify();
    }

    pub(super) fn steer_queued_message(&mut self, message_id: u64, cx: &mut Context<Self>) {
        self.controller.steer_queued(message_id);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn reorder_queued_message(
        &mut self,
        message_id: u64,
        to_index: usize,
        cx: &mut Context<Self>,
    ) {
        self.controller.reorder_queued(message_id, to_index);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn remove_queued_message(&mut self, message_id: u64, cx: &mut Context<Self>) {
        self.controller.remove_queued(message_id);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn clear_queued_messages(&mut self, cx: &mut Context<Self>) {
        self.controller.clear_queued();
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn edit_queued_message(
        &mut self,
        message_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(msg) = self.controller.remove_queued(message_id) else {
            return;
        };
        self.composer_view.update(cx, |view, cx| {
            let drafted = view.take_attachments(cx);
            let restored = msg
                .attachments
                .iter()
                .filter_map(ContextAttachment::from_queued_attachment)
                .chain(drafted)
                .collect();
            view.set_attachments(restored, cx);
        });
        let draft = self.composer.read(cx).value().to_string();
        let text = if draft.trim().is_empty() {
            msg.text
        } else if msg.text.is_empty() {
            draft
        } else {
            format!("{}\n\n{draft}", msg.text)
        };
        self.set_composer_text(text, window, cx);
        self.focus_composer(window, cx);
    }

    pub(super) fn fork_current_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.controller.thread() else {
            return;
        };
        let turn_count = self
            .controller
            .threads()
            .into_iter()
            .find(|t| t.id == thread.id)
            .map(|t| t.turn_count)
            .unwrap_or(0);
        if turn_count > 0
            && let Some(forked) = self
                .controller
                .fork_from_turn(&thread.id, (turn_count - 1) as usize)
        {
            self.show_thread(&forked, window, cx);
        }
    }

    pub fn is_full_access_prompt_open(&self, cx: &App) -> bool {
        self.full_access_dialog
            .as_ref()
            .is_some_and(|(_, handle)| handle.is_open(cx))
    }

    pub fn choose_mode(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        if mode == "full" && self.current_mode() != "full" && !self.controller.full_access_warned()
        {
            self.open_full_access_dialog(window, cx);
        } else {
            self.controller.set_mode(mode);
        }
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub(super) fn apply_full_access(&mut self, dont_warn: bool, cx: &mut Context<Self>) {
        if dont_warn {
            self.controller.set_full_access_warned();
        }
        self.controller.set_mode("full");
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    pub fn confirm_full_access(
        &mut self,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, handle)) = self.full_access_dialog.take() else {
            return;
        };
        if !handle.is_open(cx) {
            return;
        }
        if accept {
            let dont_warn = view.read(cx).dont_warn();
            self.apply_full_access(dont_warn, cx);
            handle.accept(cx);
        } else {
            handle.reject(cx);
        }
        self.focus_composer(window, cx);
    }

    pub fn choose_model(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        self.controller.set_model(value);
        self.composer_view
            .update(cx, |composer, cx| composer.notify_changed(cx));
        cx.notify();
    }

    fn open_settings(&self, setting: &str, window: &mut Window, cx: &mut App) {
        let _ = CommandRegistry::dispatch_global(
            "GLOBAL_SETTINGS",
            &serde_json::json!({ "link": format!("hikarisub://settings/{setting}") }),
            Some(window),
            cx,
        );
    }

    pub fn export_thread(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.controller.thread() else {
            return;
        };
        let Some(backend) = cx
            .try_global::<FileDialogService>()
            .map(|service| service.backend().clone())
        else {
            return;
        };
        let role = FileDialogRole::Custom("agentExport");
        let initial_dir = cx
            .try_global::<LastDirMemory>()
            .and_then(|memory| memory.directory_for(role))
            .map(PathBuf::from)
            .unwrap_or_default();
        let request = SaveFileRequest {
            role,
            prompt_ftl: Cow::Borrowed("agent-export-as-markdown-cc0fbfd2"),
            filters: vec![FileFilter::new("agent-markdown-md", ["md"])],
            suggested_name: None,
            default_extension: Some("md".to_owned()),
            initial_dir: None,
        };
        let prompt = tr_cx(cx, "agent-export-as-markdown-cc0fbfd2");
        let controller = self.controller.clone();
        let id = thread.id;
        backend.save_file(
            request,
            initial_dir,
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                if controller.export_markdown(&id, &path) {
                    return;
                }
                let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
                    return;
                };
                let message = tr_cx(cx, "agent-the-thread-couldn-t-be");
                toasts.update(cx, |host, cx| {
                    host.push(ToastLevel::Warning, message, Some(EXPORT_TOAST_TTL), cx);
                });
            }),
        );
    }

    pub(super) fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.focus_field(window, cx);
        cx.notify();
    }

    pub(super) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    fn focus_thread_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout_tier == PanelLayoutTier::Compact {
            self.compact_drawer_open = true;
        } else {
            self.side_rail_open = true;
        }
        self.sync_header(cx);
        let focus = self.thread_rail.read(cx).search_focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn on_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if self.has_active_swarm()
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
            && matches!(key, "1" | "2" | "3")
        {
            let tab = match key {
                "2" => SwarmTab::Overview,
                "3" => SwarmTab::Board,
                _ => SwarmTab::Thread,
            };
            self.set_swarm_tab(tab, window, cx);
            cx.stop_propagation();
            return;
        }
        if !self.composer_focused(window, cx) {
            return;
        }
        let plain = !mods.modified();
        let (popover_open, has_candidates) = {
            let view = self.composer_view.read(cx);
            (
                view.is_mention_popover_open(),
                !view.mention_candidates().is_empty(),
            )
        };
        if popover_open {
            let handled = match key {
                "up" if plain && has_candidates => self
                    .composer_view
                    .update(cx, |view, cx| view.move_mention_selection(-1, cx)),
                "down" if plain && has_candidates => self
                    .composer_view
                    .update(cx, |view, cx| view.move_mention_selection(1, cx)),
                "enter" | "tab" if plain && has_candidates => {
                    self.composer_view
                        .update(cx, |view, cx| view.accept_selected_mention(window, cx));
                    true
                }
                "escape" => self
                    .composer_view
                    .update(cx, |view, cx| view.close_mention_popover(cx)),
                _ => false,
            };
            if handled {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if key == "enter" && (mods.control || mods.platform) && !mods.alt && !mods.shift {
            let mode = if self.controller.thread().is_some_and(|t| t.running) {
                QueuedMessageMode::Steer
            } else {
                QueuedMessageMode::Queue
            };
            self.send_composer_with_mode(mode, window, cx);
            cx.stop_propagation();
            return;
        }
        if key == "tab" && mods.shift && !mods.control && !mods.alt && !mods.platform {
            self.cycle_workflow_mode(window, cx);
            cx.stop_propagation();
            return;
        }
        if key.eq_ignore_ascii_case("v")
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
            && self
                .composer_view
                .update(cx, |view, cx| view.paste_clipboard_attachments(cx))
        {
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if key != "escape" {
            self.double_escape.reset();
        }
        let handled = if key == "escape" {
            self.handle_escape(window, cx)
        } else if key == "tab"
            && self.layout_tier == PanelLayoutTier::Compact
            && self.compact_drawer_open
        {
            let search_focus = self.thread_rail.read(cx).search_focus_handle(cx);
            if !search_focus.is_focused(window) {
                window.focus(&search_focus, cx);
            }
            true
        } else if (mods.control && mods.shift && !mods.alt && key.eq_ignore_ascii_case("h"))
            || (mods.control && !mods.alt && !mods.shift && key == "\\")
        {
            self.toggle_threads_list(window, cx);
            true
        } else if mods.control && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("k") {
            self.focus_thread_search(window, cx);
            true
        } else {
            mods.control
                && !mods.alt
                && match key {
                    "c" => self
                        .timeline
                        .update(cx, |tv, cx| tv.copy_answer_selection(cx)),
                    "a" => self.timeline.update(cx, |tv, cx| tv.select_all_answer(cx)),
                    _ => false,
                }
        };
        if handled {
            cx.stop_propagation();
        }
    }

    pub fn toggle_details(&mut self, ask_id: u64, cx: &mut Context<Self>) {
        self.action_dock
            .update(cx, |dock, cx| dock.toggle_details(ask_id, cx));
        self.timeline
            .update(cx, |tv, cx| tv.toggle_details(ask_id, cx));
        cx.notify();
    }

    pub fn details_expanded(&self, ask_id: u64, cx: &App) -> bool {
        self.action_dock.read(cx).details_expanded(ask_id)
            || self.timeline.read(cx).details_expanded(ask_id)
    }

    pub(super) fn send_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_composer_with_mode(QueuedMessageMode::Queue, window, cx);
    }

    pub(super) fn send_composer_with_mode(
        &mut self,
        mode: QueuedMessageMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.composer.read(cx).value().to_string();
        let trimmed = text.trim();
        let has_attachments = !self.composer_view.read(cx).attachments().is_empty();
        if (trimmed.is_empty() && !has_attachments)
            || !self.controller.ready()
            || self.in_sub_agent()
        {
            return;
        }
        self.composer_view
            .update(cx, |view, cx| view.close_mention_popover(cx));
        if !trimmed.is_empty() && self.run_slash_command(trimmed, window, cx) {
            self.set_composer_text(String::new(), window, cx);
            return;
        }
        let attachments = self
            .composer_view
            .update(cx, |view, cx| view.take_attachments(cx));
        self.controller
            .send_with_attachments(trimmed, attachments, mode);
        self.set_composer_text(String::new(), window, cx);
    }

    fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composer = tr_cx(
            cx,
            if self.controller.ready() {
                "agent-ask-or-type-to-attach"
            } else {
                "agent-add-a-provider-first"
            },
        );
        if composer == self.composer_placeholder {
            return;
        }
        self.composer_placeholder = composer.clone();
        self.composer_view
            .update(cx, |view, cx| view.set_placeholder(composer, cx));
        let search_hint = tr_cx(cx, "agent-search-threads");
        self.thread_search.update(cx, |field, cx| {
            field.set_placeholder(search_hint, window, cx)
        });
        let reply_hint = tr_cx(cx, "agent-what-should-it-do-instead");
        self.action_dock.update(cx, |dock, cx| {
            dock.set_reply_placeholder(reply_hint.clone(), window, cx)
        });
        self.timeline.update(cx, |tv, cx| {
            tv.set_reply_placeholder(reply_hint, window, cx)
        });
        self.swarm_board.update(cx, |board, cx| {
            board.refresh_placeholder(window, cx);
        });
    }

    pub fn model_button_label(&self, cx: &App) -> String {
        if let Some(t) = self.controller.thread()
            && !t.model_text.is_empty()
        {
            return t.model_text;
        }
        let default = self.controller.default_model_text();
        if !default.is_empty() {
            return default;
        }
        tr_cx(cx, "agent-choose-a-model").to_string()
    }
}

impl Render for AgentPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;

        if !self.on() {
            return render_ai_off(cx).into_any_element();
        }
        self.refresh_placeholders(window, cx);
        let ready = self.controller.ready();
        let open_thread = self.controller.thread();
        let in_sub_agent = open_thread.as_ref().is_some_and(|t| t.child.is_some());
        let line = colour_to_rgba(roles.line());

        let panel_weak = cx.entity().downgrade();
        let anchors = Rc::clone(&self.anchors);
        let observed_tier = Rc::clone(&self.observed_tier);
        let last_width = Rc::clone(&self.last_panel_width);
        let last_height = Rc::clone(&self.last_panel_height);
        let forced_studio = self.forced_studio;
        let bounds_tracker = canvas(
            move |bounds, window, cx| {
                anchors.panel.set(bounds);
                let width: f32 = bounds.size.width.into();
                let height: f32 = bounds.size.height.into();
                if width <= 0.0 {
                    return;
                }
                let prev_width = last_width.get();
                let prev_height = last_height.get();
                let width_changed = prev_width > 0.0 && (width - prev_width).abs() > 1.0;
                let height_changed = prev_height > 0.0
                    && (streaming_tail_height(height) - streaming_tail_height(prev_height)).abs()
                        > 0.5;
                if (width - prev_width).abs() > 1.0 {
                    last_width.set(width);
                }
                if (height - prev_height).abs() > 1.0 {
                    last_height.set(height);
                }
                let next_tier = if forced_studio {
                    PanelLayoutTier::Studio
                } else {
                    PanelLayoutTier::from_width(bounds.size.width)
                };
                let tier_changed = next_tier != observed_tier.get();
                if tier_changed {
                    observed_tier.set(next_tier);
                }
                if tier_changed || width_changed || height_changed {
                    let panel_weak = panel_weak.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = panel_weak.update(cx, |panel, cx| {
                            panel.on_panel_resized(next_tier, width_changed, height_changed, cx);
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let has_swarm = ready && !in_sub_agent && self.has_active_swarm();
        let active_swarm_tab = if has_swarm {
            self.active_swarm_tab
        } else {
            SwarmTab::Thread
        };
        let header_height = if has_swarm && self.layout_tier == PanelLayoutTier::Compact {
            AGENT_HEADER_HEIGHT_PX + header::SWARM_COMPACT_SWITCHER_HEIGHT_PX
        } else {
            AGENT_HEADER_HEIGHT_PX
        };
        let header = self.header.clone().cached(
            StyleRefinement::default()
                .flex_none()
                .w_full()
                .h(px(header_height)),
        );

        let timeline_stage = self.timeline.clone().cached(
            StyleRefinement::default()
                .flex_1()
                .min_h(px(AGENT_TIMELINE_MIN_HEIGHT_PX))
                .min_w_0()
                .w_full(),
        );

        let tail_active = ready && self.streaming_tail.read(cx).is_active();
        let tail_height = streaming_tail_height(self.last_panel_height.get());
        let streaming_tail = tail_active.then(|| {
            self.streaming_tail.clone().cached(
                StyleRefinement::default()
                    .flex_none()
                    .w_full()
                    .h(px(tail_height)),
            )
        });

        let dock_active = ready && self.action_dock.read(cx).is_active();
        let action_dock_el = dock_active.then(|| {
            if let Some(h) = self.action_dock.read(cx).measured_height() {
                self.action_dock.read(cx).set_measuring(false);
                self.action_dock
                    .clone()
                    .cached(StyleRefinement::default().flex_none().w_full().h(h))
                    .into_any_element()
            } else {
                self.action_dock.read(cx).set_measuring(true);
                self.action_dock.clone().into_any_element()
            }
        });

        let show_composer = !ready || !in_sub_agent;
        let composer_el = show_composer.then(|| {
            if let Some(h) = self.composer_view.read(cx).measured_height() {
                self.composer_view.read(cx).set_measuring(false);
                self.composer_view
                    .clone()
                    .cached(StyleRefinement::default().flex_none().w_full().h(h))
                    .into_any_element()
            } else {
                self.composer_view.read(cx).set_measuring(true);
                self.composer_view.clone().into_any_element()
            }
        });

        let rewind_bar_el = ready.then(|| self.render_rewind_bar(window, cx)).flatten();

        let main_column = match active_swarm_tab {
            SwarmTab::Thread => div()
                .id("agentConversationColumn")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .when(self.layout_tier == PanelLayoutTier::Studio, |d| {
                    d.max_w(px(STUDIO_CONVERSATION_MAX_WIDTH_PX)).mx_auto()
                })
                .flex()
                .flex_col()
                .child(timeline_stage)
                .children(streaming_tail)
                .children(action_dock_el)
                .children(rewind_bar_el)
                .children(composer_el),
            SwarmTab::Overview => div()
                .id("agentSwarmOverviewColumn")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    self.swarm_overview.clone().cached(
                        StyleRefinement::default()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full(),
                    ),
                )
                .children(action_dock_el),
            SwarmTab::Board => div()
                .id("agentSwarmBoardColumn")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    self.swarm_board.clone().cached(
                        StyleRefinement::default()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full(),
                    ),
                )
                .children(action_dock_el),
        };

        let conversation_stage = div()
            .id("agentConversationStage")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .child(main_column);

        let vertical_divider = || div().flex_none().w(px(1.0)).h_full().bg(line);

        let show_side_rail = ready
            && !in_sub_agent
            && self.layout_tier != PanelLayoutTier::Compact
            && self.side_rail_open;
        let side_rail_width = if self.layout_tier == PanelLayoutTier::Studio {
            STUDIO_RAIL_WIDTH_PX
        } else {
            SPLIT_RAIL_WIDTH_PX
        };
        let show_inspector =
            ready && self.layout_tier == PanelLayoutTier::Studio && self.inspector_open;
        let show_compact_drawer = ready
            && !in_sub_agent
            && self.layout_tier == PanelLayoutTier::Compact
            && self.compact_drawer_open;

        let drawer_width = {
            let panel_w = self.last_panel_width.get();
            if panel_w > 0.0 {
                (panel_w - 24.0).clamp(240.0, 320.0)
            } else {
                280.0
            }
        };
        let rtl = program_direction(cx) == LayoutDirection::Rtl;
        let scrim = colour_to_rgba(roles.background().with_alpha(120));

        let body = div()
            .id("agentBody")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                flow_row(cx)
                    .size_full()
                    .when(show_side_rail, |d| {
                        d.child(
                            self.thread_rail.clone().cached(
                                StyleRefinement::default()
                                    .flex_none()
                                    .w(px(side_rail_width))
                                    .h_full(),
                            ),
                        )
                        .child(vertical_divider())
                    })
                    .child(conversation_stage)
                    .when(show_inspector, |d| {
                        d.child(vertical_divider()).child(
                            self.inspector.clone().cached(
                                StyleRefinement::default()
                                    .flex_none()
                                    .w(px(STUDIO_INSPECTOR_WIDTH_PX))
                                    .h_full(),
                            ),
                        )
                    }),
            )
            .when(show_compact_drawer, |d| {
                d.child(
                    div()
                        .id("agentCompactDrawerBackdrop")
                        .occlude()
                        .absolute()
                        .inset_0()
                        .bg(scrim)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_compact_drawer(window, cx);
                            }),
                        )
                        .child(
                            div()
                                .id("agentCompactDrawer")
                                .occlude()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .when(!rtl, |d| d.left_0().border_r_1())
                                .when(rtl, |d| d.right_0().border_l_1())
                                .w(px(drawer_width))
                                .bg(colour_to_rgba(roles.panel()))
                                .border_color(line)
                                .shadow_md()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    self.thread_rail
                                        .clone()
                                        .cached(StyleRefinement::default().size_full()),
                                ),
                        ),
                )
            });

        let mention_popover = self
            .composer_view
            .read(cx)
            .render_mention_popover(window, cx);
        div()
            .id("agentView")
            .relative()
            .track_focus(&self.focus_handle)
            .on_action(|_: &InputEnter, _, _| {})
            .capture_key_down(cx.listener(Self::on_capture_key_down))
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .type_role(TypeRole::BODY, cx)
            .line_height(relative(1.22))
            .text_align_for(program_direction(cx))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(bounds_tracker)
            .child(header)
            .child(body)
            .child(self.model_picker.clone())
            .children(mention_popover)
            .into_any_element()
    }
}

fn thread_model(controller: &AgentController) -> String {
    controller
        .thread()
        .map(|t| t.model)
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| controller.default_model())
}

fn picker_items(
    controller: &AgentController,
    current: &str,
    filter: &str,
    cx: &App,
) -> Vec<ModelPickerItem> {
    controller.picker_items(current, filter, model_picker_texts(cx), &|text| {
        picker_text(text, cx)
    })
}

fn picker_text(text: AgentPickerText<'_>, cx: &App) -> String {
    let (id, name) = match text {
        AgentPickerText::SignInWith(name) => ("agent-sign-in-with", name),
        AgentPickerText::AddKeyFor(name) => ("agent-add-a-key-for", name),
        AgentPickerText::AgentRefused => ("agent-this-agent-can-t-start", ""),
        AgentPickerText::NoComponent => ("agent-ai-component-isn-t-ready", ""),
        AgentPickerText::TimedOut => ("agent-it-took-longer-than-30", ""),
        AgentPickerText::NoList => ("agent-the-agent-sent-no-list", ""),
    };
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    tr_fmt_cx(cx, id, &args).to_string()
}

fn clear(field: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    field.update(cx, |field, cx| field.set_value("", window, cx));
}

fn render_ai_off(cx: &App) -> EmptyStateView {
    let turn_on = Button::new("agentTurnOnAi", tr_cx(cx, "agent-turn-on-ai-9c04d45d"))
        .kind(ButtonKind::Highlighted)
        .on_click(|_, _window, cx| {
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                settings.update(cx, |settings, cx| {
                    let _ = settings.set(hikari_settings::ids::AI_OFF, false, cx);
                });
            }
        });
    EmptyStateView::new(tr_cx(cx, "agent-ai-is-off"))
        .with_detail(tr_cx(cx, "agent-turn-it-on-to-use"))
        .with_icon("ai-assistant")
        .with_button(turn_on)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::{TestAppContext, VisualTestContext};
    use hikari_ai::agent_controller::AgentWorkspaceHost;
    use hikari_ai::config_store::JsonConfigStore;
    use hikari_ai::features::{AiFeaturePorts, AiFeatures};
    use hikari_ai::providers::{Model, Preset, preset_provider};
    use hikari_ai::thread::ThreadKind;
    use hikari_dock::{
        DockLayout, DockPanelMeta, DockWorkspace, FloatingWindowConfig, PanelCatalog,
        SideBarFrameState, WorkspaceEnvelope,
    };
    use hikari_settings::{Defaults, ids as setting_ids};
    use hikari_shell::{SettingsEntity, ensure_theme_initialized};
    use hikari_theme::{BuiltinTheme, ThemePicks, apply_to_gpui, builtin_resolved};
    use serde_json::json;

    use super::*;
    use crate::new_ai_settings_store;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "hikari-ai-panel-{tag}-{}-{seq}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("temp dir");
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct TestHost {
        project: Mutex<Option<String>>,
    }

    impl TestHost {
        fn new(project: Option<&str>) -> Self {
            Self {
                project: Mutex::new(project.map(str::to_owned)),
            }
        }

        fn set_project(&self, project: Option<&str>) {
            *self.project.lock().expect("project") = project.map(str::to_owned);
        }
    }

    impl AgentWorkspaceHost for TestHost {
        fn project_folder(&self) -> Option<String> {
            self.project.lock().expect("project").clone()
        }
    }

    struct SiblingPanel {
        focus: FocusHandle,
        renders: Rc<Cell<usize>>,
    }

    impl EventEmitter<PanelEvent> for SiblingPanel {}

    impl Focusable for SiblingPanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for SiblingPanel {
        fn panel_name(&self) -> &'static str {
            "Sibling"
        }
    }

    impl Panel for SiblingPanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            "Sibling"
        }
    }

    impl Render for SiblingPanel {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            div()
                .id("siblingPanel")
                .size_full()
                .track_focus(&self.focus)
        }
    }

    fn build_ready_controller(
        host: Arc<dyn AgentWorkspaceHost>,
        user_folder: PathBuf,
        cx: &mut TestAppContext,
    ) -> AgentController {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let cfg_path = user_folder.join("providers.json");
        let ports = AiFeaturePorts {
            config_store: Some(Arc::new(move || {
                Box::new(JsonConfigStore::new(cfg_path.clone()))
            })),
            ..AiFeaturePorts::default()
        };
        let features = AiFeatures::new(Arc::clone(&store), ports);
        if let Some(providers) = features.providers() {
            let mut provider = preset_provider(Preset::OpenAI, "openai", "OpenAI");
            provider.needs_key = false;
            provider.models.push(Model {
                id: "gpt-test".to_owned(),
                name: "GPT Test".to_owned(),
                ..Model::default()
            });
            providers
                .lock()
                .expect("providers")
                .add(provider, "")
                .expect("add provider");
        }
        AgentController::new(features, store, host, Some(user_folder))
    }

    #[gpui::test]
    fn streaming_token_chunks_invalidate_only_streaming_tail_without_rebuilding_rail_chrome_or_siblings(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("stream-cache");
        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        let thread_id = controller.new_thread().expect("thread");
        controller.rename(&thread_id, "OP Sign Timing");

        let sibling_renders = Rc::new(Cell::new(0usize));
        let sibling_renders_ref = Rc::clone(&sibling_renders);
        let controller_for_view = controller.clone();
        let mut agent_slot = None;
        let mut sibling_slot = None;

        let window = cx.add_window(|window, cx| {
            let agent = cx.new(|cx| AgentPanelView::new(controller_for_view, window, cx));
            let sibling = cx.new(|cx| SiblingPanel {
                focus: cx.focus_handle(),
                renders: sibling_renders_ref,
            });
            agent_slot = Some(agent.clone());
            sibling_slot = Some(sibling.clone());

            let agent_entry =
                DockPanelEntry::new(DockPanelMeta::new(PANEL_AGENT, PANEL_AGENT), agent)
                    .with_self_cached(true);
            let sibling_entry =
                DockPanelEntry::new(DockPanelMeta::new("Sibling", "Sibling"), sibling);

            let catalog = PanelCatalog::new();
            catalog.insert(agent_entry.clone());
            catalog.insert(sibling_entry.clone());

            let agent_view = agent_entry.panel_view();
            let sibling_view = sibling_entry.panel_view();
            DockWorkspace::new(
                "agent-cache-test",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |area, cx| {
                        let layout = DockLayout::h_split()
                            .child(DockLayout::tabs().panel_view(sibling_view, cx), None)
                            .child(DockLayout::tabs().panel_view(agent_view, cx), None);
                        area.set_center(layout, window, cx);
                    });
                    WorkspaceEnvelope::new("test", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 1280.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });

        let panel = agent_slot.expect("agent panel");
        let sibling = sibling_slot.expect("sibling panel");
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(1280.0), px(640.0)));
        for _ in 0..4 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let (tier, rail_open) = vcx.read(|cx| {
            let p = panel.read(cx);
            (p.layout_tier(), p.is_threads_list_open())
        });
        assert_eq!(tier, PanelLayoutTier::Split);
        assert!(rail_open);

        let engine = controller.engine().expect("engine");
        assert!(engine.begin_session_stream(&thread_id));
        vcx.run_until_parked();
        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Matched" }
            }
        }));
        vcx.run_until_parked();
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let snapshot = |vcx: &VisualTestContext| {
            vcx.read(|cx| {
                let p = panel.read(cx);
                (
                    p.streaming_tail_view().read(cx).render_count(),
                    p.timeline_view().read(cx).render_count(),
                    p.action_dock_view().read(cx).render_count(),
                    p.thread_rail_view().read(cx).render_count(),
                    p.header_view().read(cx).render_count(),
                    p.composer_sub_view().read(cx).render_count(),
                    sibling_renders.get(),
                    p.model_picker_refresh_count(),
                )
            })
        };

        let (
            tail_before,
            timeline_before,
            dock_before,
            rail_before,
            header_before,
            composer_before,
            sibling_before,
            picker_before,
        ) = snapshot(&vcx);
        assert!(tail_before >= 1);
        assert!(timeline_before >= 1);
        assert!(rail_before >= 1);
        assert!(header_before >= 1);
        assert!(composer_before >= 1);
        assert!(sibling_before >= 1);

        let chunks = [
            " the",
            " neon",
            " sign",
            " at",
            " 04:12.40",
            " on",
            " line",
            " 142.",
        ];
        for chunk in chunks {
            engine.handle_session_update(&json!({
                "sessionId": thread_id,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": chunk }
                }
            }));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }

        let (
            tail_after,
            timeline_after,
            dock_after,
            rail_after,
            header_after,
            composer_after,
            sibling_after,
            picker_after,
        ) = snapshot(&vcx);
        let streamed_text = vcx.read(|cx| {
            panel
                .read(cx)
                .streaming_tail_view()
                .read(cx)
                .text()
                .map(str::to_owned)
        });
        assert_eq!(
            streamed_text.as_deref(),
            Some("Matched the neon sign at 04:12.40 on line 142.")
        );
        assert!(
            tail_after >= tail_before + chunks.len(),
            "expected StreamingTailView to render every chunk ({tail_before} -> {tail_after})"
        );
        assert_eq!(
            timeline_after, timeline_before,
            "streaming token chunks must not rebuild cached TimelineView"
        );
        assert_eq!(
            dock_after, dock_before,
            "streaming token chunks must not rebuild cached ActionDockView"
        );
        assert_eq!(
            rail_after, rail_before,
            "streaming token chunks must not rebuild ThreadRailView"
        );
        assert_eq!(
            header_after, header_before,
            "streaming token chunks must not rebuild PanelHeaderView"
        );
        assert_eq!(
            composer_after, composer_before,
            "streaming token chunks must not rebuild ComposerView"
        );
        assert_eq!(
            sibling_after, sibling_before,
            "streaming token chunks must not rebuild sibling dock panels"
        );
        assert_eq!(
            picker_after, picker_before,
            "streaming token chunks must not call refresh_model_picker"
        );

        for _ in 0..5 {
            vcx.update(|_, cx| sibling.update(cx, |_, cx| cx.notify()));
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }
        let (
            tail_after_sibling,
            timeline_after_sibling,
            dock_after_sibling,
            rail_after_sibling,
            header_after_sibling,
            composer_after_sibling,
            sibling_after_notify,
            _,
        ) = snapshot(&vcx);
        assert!(sibling_after_notify >= sibling_after + 5);
        assert_eq!(
            timeline_after_sibling, timeline_after,
            "sibling panel redraws must not rebuild cached TimelineView"
        );
        assert_eq!(
            dock_after_sibling, dock_after,
            "sibling panel redraws must not rebuild cached ActionDockView"
        );
        assert_eq!(
            rail_after_sibling, rail_after,
            "sibling panel redraws must not rebuild ThreadRailView"
        );
        assert_eq!(
            header_after_sibling, header_after,
            "sibling panel redraws must not rebuild PanelHeaderView"
        );
        assert_eq!(
            composer_after_sibling, composer_after,
            "sibling panel redraws must not rebuild ComposerView"
        );
        assert_eq!(
            tail_after_sibling, tail_after,
            "sibling panel redraws must not rebuild StreamingTailView"
        );

        engine.end_session_stream(&thread_id);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            vcx.read(|cx| panel
                .read(cx)
                .streaming_tail_view()
                .read(cx)
                .text()
                .is_none()),
            "ending stream must settle the tail into TimelineView"
        );

        controller.notify_providers_changed();
        vcx.run_until_parked();
        let picker_after_models = vcx.read(|cx| panel.read(cx).model_picker_refresh_count());
        assert_eq!(
            picker_after_models,
            picker_before + 1,
            "ModelsChanged topic must refresh model picker"
        );
    }

    #[gpui::test]
    fn adaptive_width_tiers_and_thread_rail_fts_filters_pin_archive_and_groups(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("adaptive-rail");
        let host = Arc::new(TestHost::new(Some("/shows/frieren")));
        let controller = build_ready_controller(host.clone(), temp.0.clone(), cx);

        let ep4_honya = controller.new_thread().expect("t1");
        let engine = controller.engine().expect("engine");
        engine.handle_session_update(&json!({
            "sessionId": ep4_honya,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Locked glossary term 結界 barrier for Ep 04" }
            }
        }));
        controller.rename(&ep4_honya, "Ep 04 Translation");
        controller.set_kind(&ep4_honya, ThreadKind::Honya);

        let ep4_typeset = controller.new_thread().expect("t2");
        controller.rename(&ep4_typeset, "Ep 04 Billboard Sign");
        controller.set_kind(&ep4_typeset, ThreadKind::Typeset);
        controller.set_pinned(&ep4_typeset, true);

        host.set_project(Some("/shows/other"));
        let other_swarm = controller.new_thread().expect("t3");
        controller.rename(&other_swarm, "Other Show Swarm");
        controller.set_kind(&other_swarm, ThreadKind::Swarm);

        host.set_project(Some("/shows/frieren"));
        controller.project_changed();

        let group = controller
            .create_group(
                "Episode 04",
                "/shows/frieren",
                Some("ep04.ass".to_owned()),
                true,
            )
            .expect("group");
        assert!(controller.assign_group(&ep4_honya, Some(&group.id)));

        let controller_for_view = controller.clone();
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            AgentPanelView::new(controller_for_view, window, cx)
        });

        let resize_and_settle = |vcx: &mut VisualTestContext, width: f32| {
            vcx.simulate_resize(size(px(width), px(620.0)));
            for _ in 0..3 {
                vcx.update(|window, cx| window.draw(cx).clear(cx));
                vcx.run_until_parked();
            }
        };

        resize_and_settle(vcx, 340.0);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).layout_tier()),
            PanelLayoutTier::Compact
        );
        assert!(!vcx.read(|cx| panel.read(cx).is_threads_list_open()));
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.toggle_threads_list(window, cx));
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.read(|cx| panel.read(cx).is_threads_list_open()));

        assert!(engine.begin_session_stream(&ep4_honya));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            assert!(panel.update(cx, |p, cx| p.handle_escape(window, cx)));
        });
        assert!(
            !vcx.read(|cx| panel.read(cx).is_threads_list_open()),
            "Esc must close compact overlay drawer before stopping a running turn"
        );
        assert!(
            engine.running(&ep4_honya),
            "Esc closing compact drawer must not stop the running turn"
        );
        engine.end_session_stream(&ep4_honya);
        vcx.run_until_parked();

        resize_and_settle(vcx, 680.0);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).layout_tier()),
            PanelLayoutTier::Split
        );
        let composer_renders_before_resize =
            vcx.read(|cx| panel.read(cx).composer_sub_view().read(cx).render_count());
        resize_and_settle(vcx, 540.0);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).layout_tier()),
            PanelLayoutTier::Split
        );
        assert!(
            vcx.read(|cx| panel.read(cx).composer_sub_view().read(cx).render_count())
                > composer_renders_before_resize,
            "within-tier resize must re-measure ComposerView"
        );
        assert!(
            vcx.read(|cx| panel
                .read(cx)
                .composer_sub_view()
                .read(cx)
                .measured_height()
                .is_some()),
            "ComposerView must re-capture measured height after within-tier resize"
        );
        resize_and_settle(vcx, 680.0);
        assert!(vcx.read(|cx| panel.read(cx).is_threads_list_open()));
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.toggle_threads_list(window, cx));
        });
        assert!(!vcx.read(|cx| panel.read(cx).is_threads_list_open()));
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.toggle_threads_list(window, cx));
        });
        assert!(vcx.read(|cx| panel.read(cx).is_threads_list_open()));

        resize_and_settle(vcx, 1000.0);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).layout_tier()),
            PanelLayoutTier::Studio
        );
        assert!(!vcx.read(|cx| panel.read(cx).is_inspector_open()));
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.toggle_inspector(cx));
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(vcx.read(|cx| panel.read(cx).is_inspector_open()));

        for builtin in [
            BuiltinTheme::Light,
            BuiltinTheme::Dark,
            BuiltinTheme::HighContrastWhite,
            BuiltinTheme::HighContrastBlack,
        ] {
            vcx.update(|_, cx| {
                apply_to_gpui(
                    "test",
                    builtin_resolved(builtin, &ThemePicks::default()),
                    cx,
                );
            });
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }

        let rail = vcx.read(|cx| panel.read(cx).thread_rail_view().clone());
        let visible_project = vcx.read(|cx| rail.read(cx).visible_thread_ids());
        assert!(visible_project.contains(&ep4_honya));
        assert!(visible_project.contains(&ep4_typeset));
        assert!(
            !visible_project.contains(&other_swarm),
            "Project scope must hide other-project threads"
        );

        vcx.update(|_, cx| rail.update(cx, |r, cx| r.set_scope(ThreadScope::Global, cx)));
        let visible_global = vcx.read(|cx| rail.read(cx).visible_thread_ids());
        assert!(visible_global.contains(&other_swarm));

        vcx.update(|_, cx| rail.update(cx, |r, cx| r.set_kind_filter(Some(ThreadKind::Honya), cx)));
        assert_eq!(
            vcx.read(|cx| rail.read(cx).visible_thread_ids()),
            vec![ep4_honya.clone()]
        );

        vcx.update(|_, cx| {
            rail.update(cx, |r, cx| {
                r.set_kind_filter(None, cx);
                r.set_status_filter(ThreadStatusFilter::Pinned, cx);
            })
        });
        assert_eq!(
            vcx.read(|cx| rail.read(cx).visible_thread_ids()),
            vec![ep4_typeset.clone()]
        );

        vcx.update(|_, cx| {
            rail.update(cx, |r, cx| r.set_status_filter(ThreadStatusFilter::All, cx))
        });
        assert!(
            vcx.read(|cx| rail.read(cx).visible_group_ids())
                .contains(&group.id)
        );

        assert!(controller.set_archived(&ep4_honya, true));
        vcx.run_until_parked();
        assert!(
            !vcx.read(|cx| rail.read(cx).visible_group_ids())
                .contains(&group.id),
            "auto-tuck group must tuck out of All when all members are archived"
        );

        vcx.update(|_, cx| {
            rail.update(cx, |r, cx| {
                r.set_status_filter(ThreadStatusFilter::Archived, cx)
            })
        });
        assert!(
            vcx.read(|cx| rail.read(cx).visible_group_ids())
                .contains(&group.id)
        );
        assert_eq!(
            vcx.read(|cx| rail.read(cx).visible_thread_ids()),
            vec![ep4_honya.clone()]
        );

        assert!(controller.set_archived(&ep4_honya, false));
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            rail.update(cx, |r, cx| r.set_status_filter(ThreadStatusFilter::All, cx))
        });
        assert!(
            vcx.read(|cx| rail.read(cx).visible_group_ids())
                .contains(&group.id),
            "auto-tuck group must resurface when a member is unarchived"
        );

        vcx.update(|window, cx| {
            rail.update(cx, |r, cx| r.set_search_query("結界", window, cx));
        });
        controller.flush_store();
        vcx.run_until_parked();
        assert_eq!(
            vcx.read(|cx| rail.read(cx).visible_thread_ids()),
            vec![ep4_honya]
        );
    }

    #[gpui::test]
    fn virtualized_timeline_groups_reads_renders_thinking_and_paginates_pinned_action_dock(
        cx: &mut TestAppContext,
    ) {
        use hikari_ai::tasks::{AgentTask, TaskStatus};
        use hikari_ai::thread::{AgentThread, ThreadRepository};

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("rich-timeline-dock");
        let threads_dir = temp.0.join("ai").join("threads");
        {
            let repo = ThreadRepository::open(&threads_dir);
            let child = AgentThread {
                id: "child-ts".to_owned(),
                title: "ts-signs".to_owned(),
                updated: 20,
                task: Some(AgentTask {
                    id: "t-1".to_owned(),
                    parent: "parent-rich".to_owned(),
                    target: "signs".to_owned(),
                    status: TaskStatus::Running,
                    document_title: "ep04.ass".to_owned(),
                    lines: vec![142],
                    ..AgentTask::default()
                }),
                items: vec![json!({
                    "kind": "proposal",
                    "ask": 202,
                    "status": "open",
                    "name": "Match neon sign",
                    "rows": []
                })],
                ..AgentThread::default()
            };
            let parent = AgentThread {
                id: "parent-rich".to_owned(),
                title: "Ep 04 Rich Timeline".to_owned(),
                updated: 30,
                items: vec![
                    json!({ "kind": "user", "text": "Fix the sign at 04:12.40" }),
                    json!({
                        "kind": "ask",
                        "ask": 201,
                        "status": "open",
                        "summary": "Allow font lookup?",
                        "operation": "fonts.lookup",
                        "params": "{\"family\":\"NotoSansJP\",\"weights\":[400,700]}"
                    }),
                    json!({ "kind": "task", "task": "t-1", "child": "child-ts" }),
                ],
                ..AgentThread::default()
            };
            assert!(repo.save(&child));
            assert!(repo.save(&parent));
            repo.flush();
        }

        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        let thread_id = "parent-rich".to_owned();
        controller.open(&thread_id);
        let engine = controller.engine().expect("engine");

        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "thinking_chunk",
                "text": "Inspecting billboard sign perspective"
            }
        }));
        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "thinking_done",
                "durationMs": 3200
            }
        }));
        for (call_id, tool_name) in [
            ("c1", "read_lines"),
            ("c2", "get_frame"),
            ("c3", "find_lines"),
        ] {
            engine.handle_session_update(&json!({
                "sessionId": thread_id,
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": call_id,
                    "title": tool_name,
                    "kind": "read",
                    "status": "in_progress",
                    "rawInput": { "range": "140-150" }
                }
            }));
            engine.handle_session_update(&json!({
                "sessionId": thread_id,
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": call_id,
                    "status": "completed",
                    "content": [{ "type": "content", "content": { "type": "text", "text": "ok" } }]
                }
            }));
        }
        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "c4",
                "title": "apply_script",
                "kind": "other",
                "status": "in_progress",
                "rawInput": {}
            }
        }));
        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "c4",
                "status": "failed",
                "content": [{ "type": "content", "content": { "type": "text", "text": "err" } }]
            }
        }));
        engine.handle_session_update(&json!({
            "sessionId": thread_id,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {
                    "type": "text",
                    "text": "## Sign Fix\n\nAdjusted L142 at 04:12.40.\n\n```lua\n-- 04:12.40 L142\n```"
                }
            }
        }));

        let dispatched: Arc<Mutex<Vec<TimelineAction>>> = Arc::new(Mutex::new(Vec::new()));
        let dispatched_cb = Arc::clone(&dispatched);
        let controller_for_view = controller.clone();
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            let mut view = AgentPanelView::new(controller_for_view, window, cx);
            view.set_timeline_action(
                Arc::new(move |action, _| {
                    dispatched_cb.lock().expect("actions").push(action);
                    true
                }),
                cx,
            );
            view
        });

        vcx.simulate_resize(size(px(640.0), px(620.0)));
        for _ in 0..4 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let (rows, list_count, dock_count, page0, page0_child) = vcx.read(|cx| {
            let p = panel.read(cx);
            let tv = p.timeline_view().read(cx);
            let dock = p.action_dock_view().read(cx);
            (
                tv.visible_rows().to_vec(),
                tv.list_item_count(),
                dock.pending_count(),
                dock.active_page(),
                dock.active_entry().and_then(|e| e.from_child.clone()),
            )
        });
        assert_eq!(list_count, rows.len());
        assert!(
            rows.iter().any(|r| matches!(
                r,
                TimelineRow::ToolGroup { indices, .. } if indices.len() == 3
            )),
            "3 consecutive read tools must collapse into one ToolGroup row: {rows:?}"
        );
        assert_eq!(
            dock_count, 2,
            "both parent ask and child proposal must dock"
        );
        assert_eq!(page0, 0);
        assert_eq!(page0_child, None);

        let initial_dock_height = vcx
            .read(|cx| panel.read(cx).action_dock_view().read(cx).measured_height())
            .expect("ActionDockView must capture initial measured height");
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.toggle_details(201, cx));
        });
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }
        let expanded_dock_height = vcx
            .read(|cx| panel.read(cx).action_dock_view().read(cx).measured_height())
            .expect("ActionDockView must re-measure after toggle_details");
        assert!(
            expanded_dock_height > initial_dock_height,
            "expanding details must grow cached ActionDockView height ({initial_dock_height:?} -> {expanded_dock_height:?})"
        );
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.toggle_details(201, cx));
        });
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let dock_renders_before_page =
            vcx.read(|cx| panel.read(cx).action_dock_view().read(cx).render_count());
        vcx.update(|_, cx| {
            let dock = panel.read(cx).action_dock_view().clone();
            assert!(dock.update(cx, |d, cx| d.next_page(cx)));
        });
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let (page1, page1_child, page1_height, dock_renders_after_page) = vcx.read(|cx| {
            let dock = panel.read(cx).action_dock_view().read(cx);
            (
                dock.active_page(),
                dock.active_entry().and_then(|e| e.from_child.clone()),
                dock.measured_height(),
                dock.render_count(),
            )
        });
        assert_eq!(page1, 1);
        assert_eq!(page1_child.as_deref(), Some("ts-signs"));
        assert!(
            page1_height.is_some() && dock_renders_after_page > dock_renders_before_page,
            "next_page must trigger re-measurement through AgentPanelView"
        );

        let dock_renders_before_rail = dock_renders_after_page;
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.toggle_threads_list(window, cx));
        });
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }
        assert!(
            vcx.read(|cx| {
                let dock = panel.read(cx).action_dock_view().read(cx);
                dock.measured_height().is_some() && dock.render_count() > dock_renders_before_rail
            }),
            "toggling thread rail must re-measure ActionDockView"
        );

        vcx.update(|_, cx| {
            let dock = panel.read(cx).action_dock_view().clone();
            assert!(!dock.update(cx, |d, cx| d.next_page(cx)));
            assert!(dock.update(cx, |d, cx| d.prev_page(cx)));
        });
        assert_eq!(
            vcx.read(|cx| panel.read(cx).action_dock_view().read(cx).active_page()),
            0
        );

        vcx.update(|_, cx| {
            let tv = panel.read(cx).timeline_view().clone();
            tv.update(cx, |tv, cx| {
                tv.dispatch_timeline_action(TimelineAction::SeekVideoMs(252_400), cx);
                tv.dispatch_timeline_action(
                    TimelineAction::SelectGridLine { line_number: 142 },
                    cx,
                );
            });
        });
        assert_eq!(
            *dispatched.lock().expect("actions"),
            vec![
                TimelineAction::SeekVideoMs(252_400),
                TimelineAction::SelectGridLine { line_number: 142 },
            ]
        );
    }

    #[gpui::test]
    fn rich_composer_mentions_budget_queue_workflow_modes_and_caching_end_to_end(
        cx: &mut TestAppContext,
    ) {
        use gpui::{ClipboardItem, Image, ImageFormat};
        use hikari_ai::mentions::{BudgetLevel, ContextPayload, MentionKind};

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("rich-composer");
        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        let thread_id = controller.new_thread().expect("thread");

        let controller_for_view = controller.clone();
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            AgentPanelView::new(controller_for_view, window, cx)
        });
        vcx.simulate_resize(size(px(640.0), px(620.0)));
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.choose_mode("manual", window, cx);
                p.choose_workflow_mode(WorkflowMode::Plan, window, cx);
                p.choose_reasoning_effort(ReasoningEffort::High, cx);
            });
        });
        assert_eq!(vcx.read(|cx| panel.read(cx).current_mode()), "manual");
        assert_eq!(
            vcx.read(|cx| panel.read(cx).current_workflow_mode()),
            WorkflowMode::Plan
        );
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.cycle_workflow_mode(window, cx));
        });
        assert_eq!(
            vcx.read(|cx| panel.read(cx).current_workflow_mode()),
            WorkflowMode::Honya
        );
        assert_eq!(vcx.read(|cx| panel.read(cx).current_mode()), "manual");

        let composer = vcx.read(|cx| panel.read(cx).composer_sub_view().clone());
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.set_composer_text("Check @lines 10-20".to_owned(), window, cx);
            });
            composer.update(cx, |c, cx| {
                c.sync_mention_trigger("Check @lines 10-20", 18, cx);
            });
        });
        assert!(vcx.read(|cx| composer.read(cx).is_mention_popover_open()));
        assert_eq!(
            vcx.read(|cx| composer.read(cx).mention_candidates()[0].kind),
            MentionKind::Lines
        );
        let budget_before = vcx.read(|cx| composer.read(cx).current_budget(cx));
        vcx.update(|window, cx| {
            composer.update(cx, |c, cx| {
                assert!(c.accept_selected_mention(window, cx).is_some());
            });
        });
        assert!(!vcx.read(|cx| composer.read(cx).is_mention_popover_open()));
        assert_eq!(vcx.read(|cx| composer.read(cx).attachments().len()), 1);
        let budget_after = vcx.read(|cx| composer.read(cx).current_budget(cx));
        assert!(
            budget_after.attached_tokens > budget_before.attached_tokens,
            "attaching a domain @ mention must increase attached token budget"
        );
        assert_eq!(budget_after.level, BudgetLevel::Normal);

        let hss_file = temp.0.join("sign.hss");
        fs::write(&hss_file, "node blur { radius: 1.5 }").expect("write hss");
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.attach_dropped_paths(std::slice::from_ref(&hss_file), cx);
            });
        });
        assert_eq!(vcx.read(|cx| composer.read(cx).attachments().len()), 2);
        assert_eq!(
            vcx.read(|cx| composer.read(cx).attachments()[1].kind),
            MentionKind::Hss
        );

        let engine = controller.engine().expect("engine");
        assert!(engine.begin_session_stream(&thread_id));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.set_composer_text("Follow-up one".to_owned(), window, cx);
                p.send_composer_with_mode(QueuedMessageMode::Queue, window, cx);
                p.set_composer_text("Follow-up two".to_owned(), window, cx);
                p.send_composer_with_mode(QueuedMessageMode::Queue, window, cx);
            });
        });
        let queued = controller.queued_messages();
        assert_eq!(queued.len(), 2);
        assert_eq!(queued[0].text, "Follow-up one");
        assert_eq!(queued[0].attachments.len(), 2);
        assert_eq!(queued[1].text, "Follow-up two");

        let second_id = queued[1].id;
        vcx.update(|_, cx| {
            panel.update(cx, |p, cx| p.reorder_queued_message(second_id, 0, cx));
        });
        assert_eq!(controller.queued_messages()[0].text, "Follow-up two");

        let mut bitmap = b"BM".to_vec();
        for field in [62u32, 0, 54, 40, 2, 1, 1 | (24 << 16), 0, 8, 0, 0, 0, 0] {
            bitmap.extend_from_slice(&field.to_le_bytes());
        }
        bitmap.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        vcx.update(|window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::Bmp,
                bitmap,
            )));
            panel.update(cx, |p, cx| {
                p.set_composer_text("Unsent draft".to_owned(), window, cx);
            });
            composer.update(cx, |c, cx| {
                assert!(c.paste_clipboard_attachments(cx));
            });
        });

        let first_id = queued[0].id;
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.edit_queued_message(first_id, window, cx));
        });
        assert_eq!(controller.queued_messages().len(), 1);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).composer.read(cx).value().to_string()),
            "Follow-up one\n\nUnsent draft"
        );
        let attachments = vcx.read(|cx| composer.read(cx).attachments().to_vec());
        assert_eq!(
            attachments.len(),
            3,
            "editing a queued item must restore its attachments and keep the draft's"
        );
        let ContextPayload::Image {
            media_type,
            base64,
            width,
            height,
            ..
        } = &attachments[2].payload
        else {
            panic!("the pasted bitmap must stay an image");
        };
        assert_eq!((media_type.as_str(), *width, *height), ("image/png", 2, 1));
        assert!(base64.starts_with("iVBORw0KGgo"));

        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            vcx.read(|cx| composer.read(cx).measured_height().is_some()),
            "ComposerView must preserve #2690 height measurement caching"
        );
        engine.end_session_stream(&thread_id);

        assert_eq!(composer::mention_window_range(11, 0, 8), 0..8);
        assert_eq!(composer::mention_window_range(11, 10, 8), 3..11);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.start_new_thread(window, cx));
        });
        assert!(
            vcx.read(|cx| composer.read(cx).attachments().is_empty()),
            "starting a new thread must clear staged composer attachments"
        );
        assert!(
            !vcx.read(|cx| composer.read(cx).is_mention_popover_open()),
            "starting a new thread must close the mention popover"
        );
    }

    #[gpui::test]
    fn follow_ai_toggles_header_only_dispatches_and_pauses_on_manual_input(
        cx: &mut TestAppContext,
    ) {
        use hikari_ai::follow::{FollowDispatch, FollowMode, UiFocusHint};
        use hikari_ai::tasks::{AgentTask, TaskStatus};
        use hikari_ai::thread::{AgentThread, ThreadRepository};
        use hikari_shell::{
            ManualInputSurface, note_manual_user_input, register_manual_user_input_observer,
        };
        use std::sync::atomic::{AtomicU64, Ordering};

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("follow-ai-spotlight");
        {
            let repo = ThreadRepository::open(temp.0.join("ai").join("threads"));
            let main_thread = AgentThread {
                id: "thread-main".to_owned(),
                title: "Main Thread".to_owned(),
                updated: 30,
                ..AgentThread::default()
            };
            let bg_thread = AgentThread {
                id: "thread-bg".to_owned(),
                title: "Background Thread".to_owned(),
                updated: 10,
                ..AgentThread::default()
            };
            let child_worker = AgentThread {
                id: "child-ts-1".to_owned(),
                title: "typesetter-1".to_owned(),
                updated: 20,
                task: Some(AgentTask {
                    id: "t-42".to_owned(),
                    parent: "thread-main".to_owned(),
                    target: "signs".to_owned(),
                    status: TaskStatus::Running,
                    ..AgentTask::default()
                }),
                ..AgentThread::default()
            };
            assert!(repo.save(&main_thread));
            assert!(repo.save(&bg_thread));
            assert!(repo.save(&child_worker));
            repo.flush();
        }
        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        controller.open("thread-main");
        let engine = controller.engine().expect("engine");
        let now_ms = Arc::new(AtomicU64::new(0));
        let tick = Arc::clone(&now_ms);
        controller.set_follow_clock(Arc::new(move || {
            Duration::from_millis(tick.load(Ordering::SeqCst))
        }));

        let dispatched: Arc<Mutex<Vec<FollowDispatch>>> = Arc::new(Mutex::new(Vec::new()));
        let dispatched_cb = Arc::clone(&dispatched);
        controller.on_follow_dispatch(Arc::new(move |dispatch| {
            dispatched_cb.lock().expect("dispatched").push(dispatch);
        }));

        let pause_ctrl = controller.clone();
        cx.update(|cx| {
            register_manual_user_input_observer(
                Arc::new(move |_| {
                    pause_ctrl.pause_follow_by_user();
                }),
                cx,
            );
        });

        let ctrl_for_view = controller.clone();
        let (panel, vcx) =
            cx.add_window_view(move |window, cx| AgentPanelView::new(ctrl_for_view, window, cx));
        vcx.simulate_resize(size(px(640.0), px(520.0)));
        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        let renders = |vcx: &mut gpui::VisualTestContext| {
            vcx.read(|cx| {
                let p = panel.read(cx);
                (
                    p.header_view().read(cx).render_count(),
                    p.timeline_view().read(cx).render_count(),
                    p.composer_sub_view().read(cx).render_count(),
                )
            })
        };

        let (h0, t0, c0) = renders(vcx);

        controller.submit_ui_focus_hint(UiFocusHint::SeekVideo {
            time_ms: 5_000,
            frame: None,
            label: "video.frame_at_time".to_owned(),
            worker: None,
            document: None,
        });
        vcx.update(|_, cx| note_manual_user_input(ManualInputSurface::Grid, cx));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        assert_eq!(
            renders(vcx),
            (h0, t0, c0),
            "idle Follow AI must cause zero invalidations"
        );
        assert!(dispatched.lock().expect("dispatched").is_empty());

        controller.toggle_follow();
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        let (h1, t1, c1) = renders(vcx);
        assert!(h1 > h0, "toggling Follow AI must re-render PanelHeaderView");
        assert_eq!(
            t1, t0,
            "toggling Follow AI must not invalidate TimelineView"
        );
        assert_eq!(
            c1, c0,
            "toggling Follow AI must not invalidate ComposerView"
        );

        engine.handle_ui_focus(&json!({
            "sessionId": "thread-bg",
            "hint": { "kind": "seekVideo", "timeMs": 99_000, "label": "video.frame_at_time" }
        }));
        assert!(
            dispatched.lock().expect("dispatched").is_empty(),
            "unrelated background thread must never hijack Follow AI"
        );

        let seek_hint = UiFocusHint::SeekVideo {
            time_ms: 12_500,
            frame: None,
            label: "video.frame_at_time".to_owned(),
            worker: None,
            document: None,
        };
        engine.handle_ui_focus(&json!({
            "sessionId": "thread-main",
            "hint": { "kind": "seekVideo", "timeMs": 12500, "label": "video.frame_at_time" }
        }));
        now_ms.store(100, Ordering::SeqCst);
        controller.submit_ui_focus_hint(UiFocusHint::HighlightLines {
            line_ids: vec![1, 2],
            scroll_to: Some(1),
            label: "lines.get".to_owned(),
            worker: None,
            document: None,
        });
        now_ms.store(300, Ordering::SeqCst);
        let grid_hint = UiFocusHint::HighlightLines {
            line_ids: vec![3, 4],
            scroll_to: Some(3),
            label: "lines.get".to_owned(),
            worker: None,
            document: None,
        };
        controller.submit_ui_focus_hint(grid_hint.clone());

        vcx.update(|_, cx| note_manual_user_input(ManualInputSurface::Video, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        assert!(
            matches!(controller.follow_mode(), FollowMode::PausedByUser { .. }),
            "manual input must auto-yield Follow AI to PausedByUser"
        );
        let (h2, t2, c2) = renders(vcx);
        assert!(h2 > h1, "auto-yield pause must update header pill");
        assert_eq!(t2, t0, "auto-yield pause must not invalidate TimelineView");
        assert_eq!(c2, c0, "auto-yield pause must not invalidate ComposerView");

        now_ms.store(600, Ordering::SeqCst);
        let held_hint = UiFocusHint::SeekVideo {
            time_ms: 42_000,
            frame: None,
            label: "video.frame_at_time".to_owned(),
            worker: None,
            document: None,
        };
        controller.submit_ui_focus_hint(held_hint.clone());
        controller.resume_follow();
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
        assert!(controller.follow_mode().is_following());
        let (h3, t3, c3) = renders(vcx);
        assert!(h3 > h2, "resuming Follow AI must update header pill");
        assert_eq!(
            t3, t0,
            "resuming Follow AI must not invalidate TimelineView"
        );
        assert_eq!(
            c3, c0,
            "resuming Follow AI must not invalidate ComposerView"
        );

        controller.set_follow_worker(Some("typesetter-1".to_owned()));
        now_ms.store(900, Ordering::SeqCst);
        engine.handle_ui_focus(&json!({
            "sessionId": "child-ts-1",
            "hint": { "kind": "highlightLines", "lineIds": [9], "scrollTo": 9, "label": "lines.get" }
        }));
        let worker_hint = UiFocusHint::HighlightLines {
            line_ids: vec![9],
            scroll_to: Some(9),
            label: "lines.get".to_owned(),
            worker: Some("typesetter-1".to_owned()),
            document: None,
        };

        assert!(engine.begin_session_stream("thread-bg"));
        assert!(engine.begin_session_stream("child-ts-1"));
        engine.end_session_stream("child-ts-1");

        now_ms.store(1200, Ordering::SeqCst);
        engine.handle_ui_focus(&json!({
            "sessionId": "child-ts-1",
            "hint": { "kind": "highlightLines", "lineIds": [10], "scrollTo": 10, "label": "lines.get" }
        }));
        let worker_hint_2 = UiFocusHint::HighlightLines {
            line_ids: vec![10],
            scroll_to: Some(10),
            label: "lines.get".to_owned(),
            worker: Some("typesetter-1".to_owned()),
            document: None,
        };

        controller.open("thread-bg");

        assert_eq!(
            *dispatched.lock().expect("dispatched"),
            vec![
                FollowDispatch::Focus(seek_hint),
                FollowDispatch::Focus(grid_hint),
                FollowDispatch::Clear,
                FollowDispatch::Focus(held_hint),
                FollowDispatch::Clear,
                FollowDispatch::Focus(worker_hint),
                FollowDispatch::Clear,
                FollowDispatch::Focus(worker_hint_2),
                FollowDispatch::Clear,
            ]
        );
    }

    #[gpui::test]
    fn double_escape_three_scope_rewind_dispatches_and_handles_missing_checkpoint(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("rewind-3scope");
        let thread_id = "rewind-thread-1".to_owned();
        {
            let repo = hikari_ai::thread::ThreadRepository::open(temp.0.join("ai").join("threads"));
            let thread = hikari_ai::thread::AgentThread {
                id: thread_id.clone(),
                title: "Ep 04 Rewind".to_owned(),
                updated: 20,
                history: vec![
                    json!({"author": "user", "parts": [{"type": "text", "text": "Fix OP signs"}]}),
                    json!({"author": "assistant", "parts": [{"type": "text", "text": "Updated OP signs"}]}),
                    json!({"author": "user", "parts": [{"type": "text", "text": "Adjust ED timing"}]}),
                    json!({"author": "assistant", "parts": [{"type": "text", "text": "Shifted ED lines"}]}),
                ],
                items: vec![
                    json!({"kind": "user", "text": "Fix OP signs", "turn": 10, "history": 0}),
                    json!({"kind": "text", "text": "Updated OP signs"}),
                    json!({"kind": "user", "text": "Adjust ED timing", "turn": 20, "history": 2}),
                    json!({"kind": "text", "text": "Shifted ED lines"}),
                ],
                ..hikari_ai::thread::AgentThread::default()
            };
            assert!(repo.save(&thread));
            repo.flush();
        }
        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        controller.open(&thread_id);

        let restored_turns = Arc::new(Mutex::new(Vec::<RestoreCheckpointRequest>::new()));
        let restored_ref = Arc::clone(&restored_turns);
        let fail_next = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail_ref = Arc::clone(&fail_next);

        let controller_for_view = controller.clone();
        let window = cx.add_window(|window, cx| {
            let mut panel = AgentPanelView::new(controller_for_view, window, cx);
            panel.set_restore_checkpoint(
                Arc::new(move |req, _| {
                    if fail_ref.load(Ordering::Relaxed) {
                        RestoreCheckpointOutcome::NoCheckpoint
                    } else {
                        restored_ref.lock().expect("restored").push(req);
                        RestoreCheckpointOutcome::Restored
                    }
                }),
                cx,
            );
            panel
        });
        let panel = window.entity(cx).expect("panel");
        let mut vcx = VisualTestContext::from_window(window.into(), cx);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.focus_composer(window, cx));
            window.draw(cx).clear(cx);
        });
        assert!(vcx.read(|cx| panel.read(cx).has_restore_checkpoint()));

        let opened_first = vcx
            .update(|window, cx| panel.update(cx, |p, cx| p.handle_escape_at(1_000, window, cx)));
        assert!(!opened_first);
        assert!(!vcx.read(|cx| panel.read(cx).is_rewind_bar_open()));

        let opened_too_late = vcx
            .update(|window, cx| panel.update(cx, |p, cx| p.handle_escape_at(2_000, window, cx)));
        assert!(!opened_too_late);
        assert!(!vcx.read(|cx| panel.read(cx).is_rewind_bar_open()));

        let opened_double = vcx
            .update(|window, cx| panel.update(cx, |p, cx| p.handle_escape_at(2_300, window, cx)));
        assert!(opened_double);
        assert!(vcx.read(|cx| panel.read(cx).is_rewind_bar_open()));

        fail_next.store(true, Ordering::Relaxed);
        let missing_err = vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.execute_rewind(RewindScope::SubtitlesOnly, window, cx)
            })
        });
        assert_eq!(
            missing_err,
            Err(hikari_ai::agent_threads::RewindError::MissingCheckpoint)
        );
        assert_eq!(controller.items().len(), 4);

        fail_next.store(false, Ordering::Relaxed);
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.execute_rewind(RewindScope::SubtitlesOnly, window, cx)
                    .expect("subtitles only");
            })
        });
        assert!(!vcx.read(|cx| panel.read(cx).is_rewind_bar_open()));
        assert_eq!(controller.items().len(), 4);
        assert_eq!(restored_turns.lock().expect("restored").len(), 1);
        assert_eq!(restored_turns.lock().expect("restored")[0].turn, 20);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert!(p.open_rewind_for_review_turn(10, window, cx));
                p.execute_rewind(RewindScope::ForkThreadHere, window, cx)
                    .expect("fork thread here");
            })
        });
        let forked_id = controller.current();
        assert_ne!(forked_id, thread_id);
        assert_eq!(controller.items().len(), 2);
        assert_eq!(restored_turns.lock().expect("restored").len(), 1);

        controller.open(&thread_id);
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert!(p.open_rewind_for_review_turn(20, window, cx));
                p.execute_rewind(RewindScope::SubtitlesAndChat, window, cx)
                    .expect("subtitles and chat");
            })
        });
        assert_eq!(controller.items().len(), 2);
        assert_eq!(restored_turns.lock().expect("restored").len(), 2);
        assert_eq!(restored_turns.lock().expect("restored")[1].turn, 20);
        let composer_val = vcx.read(|cx| panel.read(cx).composer.read(cx).value().to_string());
        assert_eq!(composer_val, "Adjust ED timing");
    }

    #[gpui::test]
    fn visual_review_cards_clear_cache_on_thread_switch_and_preserve_streaming_isolation(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("visual-qa-cards");
        let clips_dir = temp.0.join("clips");
        let clip_store = ClipStore::new(clips_dir);
        let clip_meta = clip_store
            .put_bytes(
                b"fake-mp4-bytes",
                hikari_api::ClipCommit {
                    extension: "mp4".to_owned(),
                    mime_type: "video/mp4".to_owned(),
                    duration_ms: 2400,
                    renderer: Some("libass".to_owned()),
                    width: Some(640),
                    height: Some(360),
                },
            )
            .expect("commit clip");

        let before_png = visual_review::tests::test_png_bytes(4, 4, [240, 20, 20, 255]);
        let after_png = visual_review::tests::test_png_bytes(4, 4, [20, 220, 40, 255]);
        let t1 = "visual-thread-1".to_owned();
        let t2 = "visual-thread-2".to_owned();
        {
            let repo = hikari_ai::thread::ThreadRepository::open(temp.0.join("ai").join("threads"));
            let thread1 = hikari_ai::thread::AgentThread {
                id: t1.clone(),
                title: "Ep 04 Visual QA".to_owned(),
                updated: 30,
                items: vec![
                    json!({
                        "kind": "visual",
                        "title": "Billboard sign QA",
                        "renderer": "libass",
                        "timestampMs": 252400,
                        "lineNumber": 142,
                        "beforePng": hikari_ai::encode_base64(&before_png),
                        "afterPng": hikari_ai::encode_base64(&after_png),
                    }),
                    json!({
                        "kind": "tool",
                        "tool": "media.burn_clip",
                        "status": "done",
                        "output": json!({
                            "clipId": clip_meta.clip_id,
                            "uri": clip_meta.uri,
                            "mimeType": "video/mp4",
                            "renderer": "libass",
                            "durationMs": 2400,
                            "startMs": 252400,
                            "endMs": 254800,
                        }).to_string()
                    }),
                    json!({
                        "kind": "change",
                        "name": "Match neon sign",
                        "title": "ep04.ass",
                        "document": 1,
                        "changeId": 99,
                        "rows": [
                            { "row": 142, "line": 142, "before": "{\\pos(960,540)}OPEN", "after": "{\\pos(812,304)}OPEN", "change": "edited" }
                        ]
                    }),
                    json!({
                        "kind": "tool",
                        "tool": "document_script",
                        "status": "done",
                        "durationMs": 88,
                        "input": {
                            "document": 1,
                            "summary": "Batch retime OP",
                            "script": "for (const l of doc.lines) l.start += 50;"
                        },
                        "output": json!({
                            "applied": true,
                            "changed": true,
                            "dry_run": false,
                            "changeId": 105,
                            "summary": { "updated": 12, "inserted": 0, "deleted": 0, "moved": 0, "styles": 1 },
                            "sample": [{ "row": 1, "before": "A", "after": "B", "change": "edited" }]
                        }).to_string()
                    }),
                ],
                ..hikari_ai::thread::AgentThread::default()
            };
            let thread2 = hikari_ai::thread::AgentThread {
                id: t2.clone(),
                title: "Ep 05 Clean".to_owned(),
                updated: 20,
                ..hikari_ai::thread::AgentThread::default()
            };
            assert!(repo.save(&thread1));
            assert!(repo.save(&thread2));
            repo.flush();
        }

        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        controller.open(&t1);

        let engine = controller.engine().expect("engine");
        let actions = Arc::new(Mutex::new(Vec::<TimelineAction>::new()));
        let actions_ref = Arc::clone(&actions);
        let reject_actions = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reject_ref = Arc::clone(&reject_actions);

        let controller_for_view = controller.clone();
        let clip_store_for_view = clip_store.clone();
        let window = cx.add_window(|window, cx| {
            let mut panel = AgentPanelView::new(controller_for_view, window, cx);
            panel.set_clip_store(clip_store_for_view, cx);
            panel.set_timeline_action(
                Arc::new(move |action, _| {
                    if reject_ref.load(Ordering::Relaxed) {
                        return false;
                    }
                    actions_ref.lock().expect("actions").push(action);
                    true
                }),
                cx,
            );
            panel
        });
        let panel = window.entity(cx).expect("panel");
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        let timeline = vcx.read(|cx| panel.read(cx).timeline_view().clone());
        let rail = vcx.read(|cx| panel.read(cx).thread_rail_view().clone());
        let composer = vcx.read(|cx| panel.read(cx).composer_sub_view().clone());

        for _ in 0..3 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }

        assert_eq!(vcx.read(|cx| timeline.read(cx).visual_cache_len()), 2);
        assert_eq!(vcx.read(|cx| timeline.read(cx).visual_cache_bytes()), 128);

        let rail_before = vcx.read(|cx| rail.read(cx).render_count());
        let composer_before = vcx.read(|cx| composer.read(cx).render_count());

        reject_actions.store(true, Ordering::Relaxed);
        vcx.update(|_, cx| {
            timeline.update(cx, |tv, cx| {
                assert!(!tv.keep_inline_change(2, None, Some(1), cx));
                assert!(!tv.undo_inline_change(2, None, Some(1), cx));
                assert!(!tv.undo_batch_edit(3, None, Some(1), cx));
                assert!(!tv.keep_inline_change(2, Some(99), Some(1), cx));
                assert!(!tv.undo_batch_edit(3, Some(105), Some(1), cx));
            });
        });
        assert_eq!(
            vcx.read(|cx| timeline.read(cx).inline_change_state(2)),
            None
        );
        assert!(!vcx.read(|cx| timeline.read(cx).is_batch_edit_undone(3)));

        reject_actions.store(false, Ordering::Relaxed);
        vcx.update(|_, cx| {
            timeline.update(cx, |tv, cx| {
                tv.set_visual_compare_mode(0, VisualCompareMode::Before, cx);
                tv.set_visual_split_percent(0, 70, cx);
                tv.toggle_batch_script_expanded(3, cx);
                assert!(tv.keep_inline_change(2, Some(99), Some(1), cx));
                assert!(tv.undo_batch_edit(3, Some(105), Some(1), cx));
                assert!(!tv.undo_batch_edit(3, Some(105), Some(1), cx));
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let compare_state = vcx
            .read(|cx| timeline.read(cx).visual_compare_state(0))
            .expect("compare state");
        assert_eq!(compare_state.mode, VisualCompareMode::Split);
        assert_eq!(compare_state.split_percent, 70);
        assert!(compare_state.viewport_width_px > 0);
        assert!(vcx.read(|cx| timeline.read(cx).is_batch_script_expanded(3)));
        assert!(vcx.read(|cx| timeline.read(cx).is_batch_edit_undone(3)));
        assert_eq!(
            vcx.read(|cx| timeline.read(cx).inline_change_state(2)),
            Some(ChangeCardState::Kept)
        );
        assert_eq!(vcx.read(|cx| rail.read(cx).render_count()), rail_before);
        assert_eq!(
            vcx.read(|cx| composer.read(cx).render_count()),
            composer_before
        );
        let recorded = actions.lock().expect("actions").clone();
        assert!(recorded.contains(&TimelineAction::KeepChange {
            change_id: 99,
            document: Some(1),
        }));
        assert!(recorded.contains(&TimelineAction::UndoBatchEdit {
            change_id: 105,
            document: Some(1),
        }));

        assert!(engine.begin_session_stream(&t1));
        engine.handle_session_update(&json!({
            "sessionId": t1,
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Checking " }
            }
        }));
        vcx.run_until_parked();
        for _ in 0..2 {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        }
        let timeline_before_stream = vcx.read(|cx| timeline.read(cx).render_count());
        let rail_before_stream = vcx.read(|cx| rail.read(cx).render_count());
        let composer_before_stream = vcx.read(|cx| composer.read(cx).render_count());
        for chunk in ["frames ", "and ", "clips ", "complete."] {
            engine.handle_session_update(&json!({
                "sessionId": t1,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": chunk }
                }
            }));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }
        engine.end_session_stream(&t1);
        assert_eq!(
            vcx.read(|cx| timeline.read(cx).render_count()),
            timeline_before_stream
        );
        assert_eq!(
            vcx.read(|cx| rail.read(cx).render_count()),
            rail_before_stream
        );
        assert_eq!(
            vcx.read(|cx| composer.read(cx).render_count()),
            composer_before_stream
        );

        controller.open(&t2);
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(vcx.read(|cx| timeline.read(cx).visual_cache_len()), 0);
        assert_eq!(vcx.read(|cx| timeline.read(cx).visual_cache_bytes()), 0);
    }

    #[gpui::test]
    fn four_worker_swarm_ui_end_to_end_tabs_matrix_qa_bible_commands_and_caching(
        cx: &mut TestAppContext,
    ) {
        use std::collections::BTreeSet;

        use hikari_ai::swarm::{
            BoardMessage, HonyaBibleEntry, HonyaCharacterEntry, HonyaTermPolicy, LineFieldMask,
            LineFieldScope, QaArtifactKind, QaStatus, QaTimelineEntry, SignBlockScope,
            SwarmBudgetSnapshot, SwarmCommand, SwarmEvent, SwarmGoal, SwarmGroup, SwarmModelRef,
            SwarmPlan, SwarmRunState, SwarmScope, SwarmSnapshot, SwarmTaskItem, SwarmTaskStatus,
            WorkerSnapshot, WorkerState, WorkerTokenUsage,
        };
        use hikari_ai::tasks::{AgentTask, TaskStatus};
        use hikari_ai::thread::{AgentThread, ThreadRepository};

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("swarm-ui-e2e");
        let project_dir = temp.0.join("ep04_project");
        fs::create_dir_all(&project_dir).expect("project dir");
        fs::write(
            project_dir.join("CHARACTERS.md"),
            "# Characters\n\n<!-- honya:data\n{\"characters\":[{\"jp_name\":\"フリーレン\",\"translated_name\":\"Frieren\",\"gender\":\"she/her\",\"honorific\":\"none\",\"speech_style\":\"calm archaic\"}]}\nhonya:data -->\n",
        )
        .expect("characters");

        let threads_dir = temp.0.join("ai").join("threads");
        {
            let repo = ThreadRepository::open(&threads_dir);
            let child = AgentThread {
                id: "child-ts-signs".to_owned(),
                title: "ts-signs".to_owned(),
                updated: 20,
                task: Some(AgentTask {
                    id: "task-ts".to_owned(),
                    parent: "swarm-parent".to_owned(),
                    target: "signs".to_owned(),
                    status: TaskStatus::Running,
                    document_title: "ep04.ass".to_owned(),
                    lines: vec![142],
                    ..AgentTask::default()
                }),
                items: vec![json!({
                    "kind": "ask",
                    "ask": 701,
                    "status": "open",
                    "summary": "Install NotoSansJP-Bold?",
                    "operation": "fonts.install"
                })],
                ..AgentThread::default()
            };
            let parent = AgentThread {
                id: "swarm-parent".to_owned(),
                title: "Ep 04 Production Swarm".to_owned(),
                updated: 30,
                kind: ThreadKind::Swarm,
                swarm_workers: 4,
                items: vec![
                    json!({ "kind": "user", "text": "Run Episode 04 production swarm" }),
                    json!({ "kind": "task", "task": "task-ts", "child": "child-ts-signs" }),
                ],
                ..AgentThread::default()
            };
            assert!(repo.save(&child));
            assert!(repo.save(&parent));
            repo.flush();
        }

        let host = Arc::new(TestHost::new(Some(
            project_dir.to_str().expect("utf8 path"),
        )));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        controller.open("swarm-parent");

        let recorded_commands: Arc<Mutex<Vec<(String, SwarmCommand)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let commands_sink = Arc::clone(&recorded_commands);
        let ctrl_for_cmd = controller.clone();
        controller.set_swarm_command_handler(Some(Arc::new(move |swarm_id, cmd| {
            commands_sink
                .lock()
                .expect("commands")
                .push((swarm_id.to_owned(), cmd.clone()));
            let Some(mut snap) = ctrl_for_cmd.swarm_snapshot(swarm_id) else {
                return Ok(());
            };
            match cmd {
                SwarmCommand::PauseWorker { worker, .. } => {
                    if let Some(w) = snap.workers.iter_mut().find(|w| w.name == *worker) {
                        w.state = WorkerState::Paused;
                        ctrl_for_cmd.apply_swarm_event(SwarmEvent::WorkerUpdated {
                            swarm_id: swarm_id.to_owned(),
                            worker: Box::new(w.clone()),
                        });
                    }
                }
                SwarmCommand::ResumeWorker { worker } => {
                    if let Some(w) = snap.workers.iter_mut().find(|w| w.name == *worker) {
                        w.state = WorkerState::Waiting;
                        ctrl_for_cmd.apply_swarm_event(SwarmEvent::WorkerUpdated {
                            swarm_id: swarm_id.to_owned(),
                            worker: Box::new(w.clone()),
                        });
                    }
                }
                SwarmCommand::SwitchWorkerModel { target, model, .. } => {
                    if let Some(w) = snap.workers.iter_mut().find(|w| w.name == *target) {
                        w.model = model.clone();
                        w.history_length += 1;
                        ctrl_for_cmd.apply_swarm_event(SwarmEvent::WorkerUpdated {
                            swarm_id: swarm_id.to_owned(),
                            worker: Box::new(w.clone()),
                        });
                    }
                }
                SwarmCommand::KillWorker { worker, .. } => {
                    if let Some(w) = snap.workers.iter_mut().find(|w| w.name == *worker) {
                        w.state = WorkerState::Killed;
                        ctrl_for_cmd.apply_swarm_event(SwarmEvent::WorkerUpdated {
                            swarm_id: swarm_id.to_owned(),
                            worker: Box::new(w.clone()),
                        });
                    }
                }
                SwarmCommand::StopAll { reason } => {
                    ctrl_for_cmd.apply_swarm_event(SwarmEvent::StateChanged {
                        swarm_id: swarm_id.to_owned(),
                        state: SwarmRunState::Stopped,
                        reason: reason.clone(),
                    });
                }
                SwarmCommand::SetQaStatus {
                    seq,
                    artifact_index,
                    status,
                    note,
                } => {
                    let idx = artifact_index.unwrap_or(0);
                    if let Some(entry) = snap
                        .qa_timeline
                        .iter_mut()
                        .find(|e| e.seq == *seq && e.artifact_index == idx)
                    {
                        entry.status = *status;
                        if *status == QaStatus::FixRequested {
                            let next_seq = snap.board_head_seq + 1;
                            let detail = note
                                .as_deref()
                                .unwrap_or("Please inspect and fix this artifact.");
                            let msg = BoardMessage {
                                seq: next_seq,
                                timestamp_ms: 1_700_000_500,
                                from: "user".to_owned(),
                                channel: "#qa".to_owned(),
                                mentions: vec![entry.worker.clone()],
                                body: format!("@{} [fix #{}] {}", entry.worker, entry.seq, detail),
                                artifact_seqs: None,
                            };
                            entry.fix_seq = Some(next_seq);
                            ctrl_for_cmd.apply_swarm_event(SwarmEvent::BoardPosted {
                                swarm_id: swarm_id.to_owned(),
                                message: msg,
                            });
                        }
                        ctrl_for_cmd.apply_swarm_event(SwarmEvent::QaUpdated {
                            swarm_id: swarm_id.to_owned(),
                            entry: entry.clone(),
                        });
                    }
                }
                SwarmCommand::UpdateHonyaTerm { entry } => {
                    if let Some(slot) = snap.honya_bible.iter_mut().find(|e| e.term == entry.term) {
                        *slot = entry.clone();
                    } else {
                        snap.honya_bible.push(entry.clone());
                    }
                    ctrl_for_cmd.apply_swarm_event(SwarmEvent::HonyaUpdated {
                        swarm_id: swarm_id.to_owned(),
                        entries: snap.honya_bible,
                        snapshot: None,
                    });
                }
                SwarmCommand::PostMessage {
                    from,
                    channel,
                    to,
                    body,
                } => {
                    let next_seq = snap.board_head_seq + 1;
                    ctrl_for_cmd.apply_swarm_event(SwarmEvent::BoardPosted {
                        swarm_id: swarm_id.to_owned(),
                        message: BoardMessage {
                            seq: next_seq,
                            timestamp_ms: 1_700_000_600,
                            from: from.clone().unwrap_or_else(|| "user".to_owned()),
                            channel: channel.clone().unwrap_or_else(|| "#general".to_owned()),
                            mentions: to.clone().unwrap_or_default(),
                            body: body.clone(),
                            artifact_seqs: None,
                        },
                    });
                }
                SwarmCommand::PauseAll => {
                    ctrl_for_cmd.apply_swarm_event(SwarmEvent::StateChanged {
                        swarm_id: swarm_id.to_owned(),
                        state: SwarmRunState::Paused,
                        reason: None,
                    });
                }
                SwarmCommand::ResumeAll => {
                    ctrl_for_cmd.apply_swarm_event(SwarmEvent::StateChanged {
                        swarm_id: swarm_id.to_owned(),
                        state: SwarmRunState::Running,
                        reason: None,
                    });
                }
            }
            Ok(())
        })));

        let initial_snapshot = SwarmSnapshot {
            swarm_id: "swarm-ep04".to_owned(),
            session_id: "swarm-parent".to_owned(),
            title: "Ep 04 Production Swarm".to_owned(),
            state: SwarmRunState::Running,
            coordinator_model: SwarmModelRef {
                provider_id: "openai".to_owned(),
                model: "gpt-test".to_owned(),
            },
            coordinator_mode: "auto".to_owned(),
            max_active_workers: 6,
            plan: Some(SwarmPlan {
                goal: SwarmGoal {
                    title: "Ship Episode 04".to_owned(),
                    line: "Translate dialogue, match signs, pass visual QC".to_owned(),
                },
                groups: vec![
                    SwarmGroup {
                        id: "g-tl".to_owned(),
                        title: "Dialogue Translation".to_owned(),
                        status: SwarmTaskStatus::InProgress,
                        task_ids: vec!["t-act1".to_owned(), "t-act2".to_owned()],
                    },
                    SwarmGroup {
                        id: "g-ts".to_owned(),
                        title: "Typesetting & Signs".to_owned(),
                        status: SwarmTaskStatus::InProgress,
                        task_ids: vec!["t-signs".to_owned()],
                    },
                    SwarmGroup {
                        id: "g-qc".to_owned(),
                        title: "QC Verification".to_owned(),
                        status: SwarmTaskStatus::Pending,
                        task_ids: vec!["t-qc".to_owned()],
                    },
                ],
                tasks: vec![
                    SwarmTaskItem {
                        id: "t-act1".to_owned(),
                        title: "Translate Act 1".to_owned(),
                        status: SwarmTaskStatus::Done,
                        owner: Some("tl-act1".to_owned()),
                        group_id: Some("g-tl".to_owned()),
                        note: None,
                    },
                    SwarmTaskItem {
                        id: "t-act2".to_owned(),
                        title: "Translate Act 2".to_owned(),
                        status: SwarmTaskStatus::InProgress,
                        owner: Some("tl-act2".to_owned()),
                        group_id: Some("g-tl".to_owned()),
                        note: None,
                    },
                    SwarmTaskItem {
                        id: "t-signs".to_owned(),
                        title: "Match 14 signs".to_owned(),
                        status: SwarmTaskStatus::InProgress,
                        owner: Some("ts-signs".to_owned()),
                        group_id: Some("g-ts".to_owned()),
                        note: None,
                    },
                    SwarmTaskItem {
                        id: "t-qc".to_owned(),
                        title: "Full QC pass".to_owned(),
                        status: SwarmTaskStatus::Pending,
                        owner: Some("qc-pass".to_owned()),
                        group_id: Some("g-qc".to_owned()),
                        note: None,
                    },
                ],
            }),
            workers: vec![
                WorkerSnapshot {
                    name: "tl-act1".to_owned(),
                    role: "translator".to_owned(),
                    spawned_by: Some("coordinator".to_owned()),
                    model: SwarmModelRef {
                        provider_id: "anthropic".to_owned(),
                        model: "claude-sonnet-4-6".to_owned(),
                    },
                    mode: "auto".to_owned(),
                    state: WorkerState::Waiting,
                    scope: SwarmScope::LineField(LineFieldScope {
                        document: 1,
                        lines: BTreeSet::new(),
                        line_range: Some((1, 170)),
                        fields: LineFieldMask::TEXT.union(LineFieldMask::TRANSLATION),
                    }),
                    scope_label: "ep04.ass L1..170 (text)".to_owned(),
                    channels: vec!["#general".to_owned(), "#translation".to_owned()],
                    tokens: WorkerTokenUsage {
                        input_tokens: 4_000,
                        output_tokens: 1_500,
                        total_tokens: 5_500,
                        cost_usd: 0.18,
                    },
                    read_seq: 1,
                    last_post_seq: 1,
                    current_task: Some("Act 1 done".to_owned()),
                    history_length: 4,
                },
                WorkerSnapshot {
                    name: "tl-act2".to_owned(),
                    role: "translator".to_owned(),
                    spawned_by: Some("coordinator".to_owned()),
                    model: SwarmModelRef {
                        provider_id: "anthropic".to_owned(),
                        model: "claude-sonnet-4-6".to_owned(),
                    },
                    mode: "auto".to_owned(),
                    state: WorkerState::Working,
                    scope: SwarmScope::LineField(LineFieldScope {
                        document: 1,
                        lines: BTreeSet::new(),
                        line_range: Some((171, 340)),
                        fields: LineFieldMask::TEXT.union(LineFieldMask::TRANSLATION),
                    }),
                    scope_label: "ep04.ass L171..340 (text)".to_owned(),
                    channels: vec!["#general".to_owned(), "#translation".to_owned()],
                    tokens: WorkerTokenUsage {
                        input_tokens: 3_200,
                        output_tokens: 900,
                        total_tokens: 4_100,
                        cost_usd: 0.14,
                    },
                    read_seq: 1,
                    last_post_seq: 0,
                    current_task: Some("Translating L210..260".to_owned()),
                    history_length: 3,
                },
                WorkerSnapshot {
                    name: "ts-signs".to_owned(),
                    role: "typesetter".to_owned(),
                    spawned_by: Some("coordinator".to_owned()),
                    model: SwarmModelRef {
                        provider_id: "openai".to_owned(),
                        model: "gpt-6.3-astra".to_owned(),
                    },
                    mode: "auto".to_owned(),
                    state: WorkerState::Working,
                    scope: SwarmScope::SignBlock(SignBlockScope {
                        document: 1,
                        blocks: BTreeSet::from(["sign-billboard".to_owned()]),
                        allowed_styles: BTreeSet::from(["Sign-Neon".to_owned()]),
                        time_range: None,
                        may_insert: true,
                        may_edit_own_lines: true,
                    }),
                    scope_label: "14 signs (Sign-Neon)".to_owned(),
                    channels: vec!["#general".to_owned(), "#qa".to_owned()],
                    tokens: WorkerTokenUsage {
                        input_tokens: 6_000,
                        output_tokens: 2_000,
                        total_tokens: 8_000,
                        cost_usd: 0.31,
                    },
                    read_seq: 2,
                    last_post_seq: 2,
                    current_task: Some("Billboard perspective L142".to_owned()),
                    history_length: 5,
                },
                WorkerSnapshot {
                    name: "qc-pass".to_owned(),
                    role: "qc".to_owned(),
                    spawned_by: Some("coordinator".to_owned()),
                    model: SwarmModelRef {
                        provider_id: "google".to_owned(),
                        model: "gemini-3.8-flash".to_owned(),
                    },
                    mode: "auto".to_owned(),
                    state: WorkerState::Waiting,
                    scope: SwarmScope::ReadOnly,
                    scope_label: "read-only".to_owned(),
                    channels: vec!["#general".to_owned(), "#qa".to_owned()],
                    tokens: WorkerTokenUsage::default(),
                    read_seq: 2,
                    last_post_seq: 0,
                    current_task: None,
                    history_length: 1,
                },
            ],
            board_head_seq: 2,
            board: vec![
                BoardMessage {
                    seq: 1,
                    timestamp_ms: 1_700_000_100,
                    from: "coordinator".to_owned(),
                    channel: "#translation".to_owned(),
                    mentions: vec!["tl-act1".to_owned(), "tl-act2".to_owned()],
                    body: "@tl-act1 @tl-act2 translate ep04.ass using locked Honya glossary."
                        .to_owned(),
                    artifact_seqs: None,
                },
                BoardMessage {
                    seq: 2,
                    timestamp_ms: 1_700_000_200,
                    from: "ts-signs".to_owned(),
                    channel: "#qa".to_owned(),
                    mentions: vec!["coordinator".to_owned(), "qc-pass".to_owned()],
                    body: "Rendered billboard sign at 04:12.40 L142.".to_owned(),
                    artifact_seqs: Some(vec![2]),
                },
            ],
            qa_timeline: vec![
                QaTimelineEntry {
                    seq: 2,
                    artifact_index: 0,
                    worker: "ts-signs".to_owned(),
                    kind: QaArtifactKind::Screenshot,
                    uri: "hikari://clips/sign-142.png".to_owned(),
                    timestamp_ms: 252_400,
                    line_id: Some(142),
                    caption: "Neon billboard sign".to_owned(),
                    status: QaStatus::Pending,
                    fix_seq: None,
                },
                QaTimelineEntry {
                    seq: 2,
                    artifact_index: 1,
                    worker: "ts-signs".to_owned(),
                    kind: QaArtifactKind::Clip,
                    uri: "hikari://clips/pan-210.mp4".to_owned(),
                    timestamp_ms: 488_120,
                    line_id: Some(210),
                    caption: "Moving train pan".to_owned(),
                    status: QaStatus::Pending,
                    fix_seq: None,
                },
            ],
            honya_bible: vec![
                HonyaBibleEntry {
                    term: "魔王".to_owned(),
                    translation: "Demon King".to_owned(),
                    policy: HonyaTermPolicy::Locked,
                    notes: Some("Title used throughout show".to_owned()),
                    proposed_by: Some("tl-act1".to_owned()),
                    conflict: false,
                },
                HonyaBibleEntry {
                    term: "結界".to_owned(),
                    translation: "Barrier".to_owned(),
                    policy: HonyaTermPolicy::Preferred,
                    notes: Some("tl-act2 proposed Ward".to_owned()),
                    proposed_by: Some("tl-act1".to_owned()),
                    conflict: true,
                },
            ],
            honya: None,
            honya_characters: vec![HonyaCharacterEntry {
                name: "フェルン".to_owned(),
                translated_name: "Fern".to_owned(),
                pronouns: Some("she/her".to_owned()),
                honorific: Some("-sama".to_owned()),
                speech_style: Some("polite desu/masu".to_owned()),
                notes: None,
            }],
            budget: SwarmBudgetSnapshot {
                input_tokens: 13_200,
                output_tokens: 4_400,
                total_tokens: 17_600,
                spent_usd: 0.63,
                max_tokens: Some(200_000),
                max_cost_usd: Some(5.0),
                daily_remaining_usd: Some(9.37),
                exceeded: false,
                exceeded_reason: None,
            },
            reason: None,
        };
        controller.apply_swarm_event(SwarmEvent::Snapshot {
            swarm_id: "swarm-ep04".to_owned(),
            snapshot: Box::new(initial_snapshot),
        });

        let timeline_actions: Arc<Mutex<Vec<TimelineAction>>> = Arc::new(Mutex::new(Vec::new()));
        let timeline_actions_cb = Arc::clone(&timeline_actions);
        let locked_terms: Arc<Mutex<Vec<HonyaBibleEntry>>> = Arc::new(Mutex::new(Vec::new()));
        let locked_terms_cb = Arc::clone(&locked_terms);

        let controller_for_view = controller.clone();
        let (panel, vcx) = cx.add_window_view(move |window, cx| {
            let mut view = AgentPanelView::new(controller_for_view, window, cx);
            view.set_timeline_action(
                Arc::new(move |action, _| {
                    timeline_actions_cb.lock().expect("actions").push(action);
                    true
                }),
                cx,
            );
            view.set_honya_lock_callback(
                Arc::new(move |entry, _| {
                    locked_terms_cb.lock().expect("locks").push(entry.clone());
                }),
                cx,
            );
            view
        });

        let settle = |vcx: &mut VisualTestContext| {
            for _ in 0..3 {
                vcx.update(|window, cx| window.draw(cx).clear(cx));
                vcx.run_until_parked();
            }
        };

        for width in [340.0, 680.0, 1000.0] {
            vcx.simulate_resize(size(px(width), px(640.0)));
            settle(vcx);
            let expected_tier = PanelLayoutTier::from_width(px(width));
            assert_eq!(vcx.read(|cx| panel.read(cx).layout_tier()), expected_tier);
        }
        assert!(
            vcx.read(|cx| panel
                .read(cx)
                .swarm_overview_view()
                .read(cx)
                .is_bible_open()),
            "entering Studio tier must open Honya Bible drawer by default"
        );

        vcx.update(|window, cx| {
            let focus = panel.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        vcx.simulate_keystrokes("ctrl-2");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Overview
        );

        vcx.simulate_keystrokes("ctrl-3");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Board
        );

        vcx.simulate_keystrokes("ctrl-1");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Thread
        );

        vcx.simulate_keystrokes("ctrl-2");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Overview
        );

        let groups = vcx.read(|cx| {
            panel
                .read(cx)
                .swarm_overview_view()
                .read(cx)
                .outcome_groups()
        });
        let stages: Vec<OutcomeStage> = groups.iter().map(|g| g.stage.clone()).collect();
        assert_eq!(
            stages,
            vec![
                OutcomeStage::Translation,
                OutcomeStage::Typesetting,
                OutcomeStage::Qc,
            ]
        );
        assert_eq!(groups[0].workers.len(), 2);
        assert_eq!(groups[1].workers.len(), 1);
        assert_eq!(groups[2].workers.len(), 1);

        let dock_attribution = vcx.read(|cx| {
            let dock = panel.read(cx).action_dock_view().read(cx);
            (
                dock.pending_count(),
                dock.active_entry().and_then(|e| e.from_child.clone()),
            )
        });
        assert_eq!(dock_attribution, (1, Some("ts-signs".to_owned())));

        let overview = vcx.read(|cx| panel.read(cx).swarm_overview_view().clone());
        let board = vcx.read(|cx| panel.read(cx).swarm_board_view().clone());

        let timeline_renders_before_swarm =
            vcx.read(|cx| panel.read(cx).timeline_view().read(cx).render_count());
        let overview_renders_before_swarm = vcx.read(|cx| overview.read(cx).render_count());
        controller.apply_swarm_event(SwarmEvent::BudgetUpdated {
            swarm_id: "swarm-ep04".to_owned(),
            budget: SwarmBudgetSnapshot {
                input_tokens: 14_000,
                output_tokens: 4_800,
                total_tokens: 18_800,
                spent_usd: 0.68,
                max_tokens: Some(200_000),
                max_cost_usd: Some(5.0),
                daily_remaining_usd: Some(9.32),
                exceeded: false,
                exceeded_reason: None,
            },
        });
        settle(vcx);
        assert!(
            vcx.read(|cx| overview.read(cx).render_count()) > overview_renders_before_swarm,
            "SwarmChanged must update SwarmOverviewView"
        );
        assert_eq!(
            vcx.read(|cx| panel.read(cx).timeline_view().read(cx).render_count()),
            timeline_renders_before_swarm,
            "SwarmChanged must not rebuild unrelated cached TimelineView"
        );

        let (merged_terms, merged_chars) = vcx.read(|cx| overview.read(cx).cached_bible_entries());
        assert_eq!(merged_terms.len(), 2);
        assert_eq!(merged_chars.len(), 2);
        fs::remove_file(project_dir.join("CHARACTERS.md")).expect("remove characters");
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            vcx.read(|cx| overview.read(cx).cached_bible_entries().1.len()),
            2,
            "render() must use cached Honya bible data without synchronous disk I/O"
        );

        let overview_before_stream = vcx.read(|cx| overview.read(cx).render_count());
        let board_before_stream = vcx.read(|cx| board.read(cx).render_count());
        let engine = controller.engine().expect("engine");
        assert!(engine.begin_session_stream("swarm-parent"));
        vcx.run_until_parked();
        engine.handle_session_update(&json!({
            "sessionId": "swarm-parent",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Coordinator status note." }
            }
        }));
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| overview.read(cx).render_count()),
            overview_before_stream,
            "StreamChunk must not rebuild cached SwarmOverviewView"
        );
        assert_eq!(
            vcx.read(|cx| board.read(cx).render_count()),
            board_before_stream,
            "StreamChunk must not rebuild cached SwarmBoardView"
        );
        engine.end_session_stream("swarm-parent");
        settle(vcx);

        vcx.update(|_, cx| {
            overview.update(cx, |ov, cx| {
                ov.jump_qa_entry(2, 0, cx);
                ov.approve_qa_entry(2, 1, cx);
                ov.request_fix_qa_entry(2, 0, "Lower blur to 1.4", cx);
            });
        });
        settle(vcx);

        assert_eq!(
            *timeline_actions.lock().expect("actions"),
            vec![
                TimelineAction::SeekVideoMs(252_400),
                TimelineAction::SelectGridLine { line_number: 142 },
            ]
        );
        let snap_after_qa = controller
            .active_swarm_snapshot()
            .expect("snapshot after qa");
        assert_eq!(snap_after_qa.qa_timeline[1].status, QaStatus::Approved);
        assert_eq!(snap_after_qa.qa_timeline[0].status, QaStatus::FixRequested);
        assert!(
            snap_after_qa
                .board
                .iter()
                .any(|m| m.body.contains("@ts-signs") && m.body.contains("Lower blur to 1.4")),
            "Request Fix must roundtrip a targeted @ts-signs post onto the Shared Board"
        );

        let conflict_term = snap_after_qa
            .honya_bible
            .iter()
            .find(|e| e.conflict)
            .cloned()
            .expect("conflict term");
        vcx.update(|_, cx| {
            overview.update(cx, |ov, cx| ov.lock_honya_term(&conflict_term, cx));
        });
        settle(vcx);
        assert_eq!(locked_terms.lock().expect("locks").len(), 1);
        assert_eq!(
            locked_terms.lock().expect("locks")[0].policy,
            HonyaTermPolicy::Locked
        );
        assert!(
            !controller
                .active_swarm_snapshot()
                .expect("snap")
                .honya_bible
                .iter()
                .any(|e| e.conflict),
            "Locking the conflict entry must clear its conflict state"
        );

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.open_swarm_worker_model_picker(
                    "swarm-ep04".to_owned(),
                    "tl-act1".to_owned(),
                    Bounds::default(),
                    window,
                    cx,
                );
            });
            let picker = panel.read(cx).model_picker.clone();
            picker.update(cx, |_, cx| {
                cx.emit(ModelPickerEvent::Chosen("openai\tgpt-test".to_owned()));
            });
        });
        settle(vcx);
        assert_eq!(
            controller
                .active_swarm_snapshot()
                .expect("snap")
                .workers
                .iter()
                .find(|w| w.name == "tl-act1")
                .expect("tl-act1")
                .model,
            SwarmModelRef {
                provider_id: "openai".to_owned(),
                model: "gpt-test".to_owned(),
            }
        );

        vcx.update(|_, cx| {
            overview.update(cx, |ov, cx| ov.pause_or_resume_worker("tl-act2", cx));
        });
        settle(vcx);
        assert_eq!(
            controller
                .active_swarm_snapshot()
                .expect("snap")
                .workers
                .iter()
                .find(|w| w.name == "tl-act2")
                .expect("tl-act2")
                .state,
            WorkerState::Paused
        );

        vcx.update(|_, cx| {
            overview.update(cx, |ov, cx| ov.pause_or_resume_worker("tl-act2", cx));
        });
        settle(vcx);
        assert_eq!(
            controller
                .active_swarm_snapshot()
                .expect("snap")
                .workers
                .iter()
                .find(|w| w.name == "tl-act2")
                .expect("tl-act2")
                .state,
            WorkerState::Waiting
        );

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.inspect_swarm_worker("ts-signs".to_owned(), window, cx)
            });
        });
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Board
        );
        assert_eq!(
            vcx.read(|cx| board.read(cx).worker_filter().map(str::to_owned)),
            Some("ts-signs".to_owned())
        );
        assert!(vcx.read(|cx| {
            board
                .read(cx)
                .visible_messages()
                .iter()
                .all(|m| m.from == "ts-signs" || m.mentions.iter().any(|x| x == "ts-signs"))
        }));

        vcx.update(|_, cx| {
            board.update(cx, |b, cx| {
                let accepted = b.post_steer(Some("ts-signs"), "Nudge 4px up", cx);
                assert!(accepted.is_some());
            });
        });
        settle(vcx);
        assert!(
            controller
                .active_swarm_snapshot()
                .expect("snap")
                .board
                .iter()
                .any(|m| m.body == "@ts-signs Nudge 4px up")
        );

        vcx.update(|_, cx| {
            overview.update(cx, |ov, cx| {
                ov.kill_worker("qc-pass", cx);
                ov.emergency_stop_all(cx);
            });
        });
        settle(vcx);
        let final_snap = controller.active_swarm_snapshot().expect("final snap");
        assert_eq!(
            final_snap
                .workers
                .iter()
                .find(|w| w.name == "qc-pass")
                .expect("qc-pass")
                .state,
            WorkerState::Killed
        );
        assert_eq!(final_snap.state, SwarmRunState::Stopped);

        let commands = recorded_commands.lock().expect("commands");
        assert!(commands.iter().any(|(_, c)| matches!(c, SwarmCommand::SwitchWorkerModel { target, .. } if target == "tl-act1")));
        assert!(commands.iter().any(
            |(_, c)| matches!(c, SwarmCommand::PauseWorker { worker, .. } if worker == "tl-act2")
        ));
        assert!(commands.iter().any(
            |(_, c)| matches!(c, SwarmCommand::ResumeWorker { worker } if worker == "tl-act2")
        ));
        assert!(commands.iter().any(
            |(_, c)| matches!(c, SwarmCommand::KillWorker { worker, .. } if worker == "qc-pass")
        ));
        assert!(
            commands
                .iter()
                .any(|(_, c)| matches!(c, SwarmCommand::StopAll { .. }))
        );

        vcx.update(|window, cx| {
            overview.update(cx, |ov, cx| {
                ov.begin_qa_fix(2, 0, "ts-signs".to_owned(), window, cx)
            });
        });
        let plain_thread = controller.new_thread().expect("plain thread");
        controller.open(&plain_thread);
        settle(vcx);
        assert!(
            !vcx.read(|cx| panel.read(cx).has_active_swarm()),
            "non-Swarm thread must not inherit another thread's Swarm snapshot"
        );
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Thread
        );
        vcx.update(|window, cx| {
            let focus = panel.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        vcx.simulate_keystrokes("ctrl-2");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Thread,
            "Ctrl+2 must not switch to Swarm Overview on a non-Swarm thread"
        );

        controller.open("child-ts-signs");
        settle(vcx);
        assert!(
            !vcx.read(|cx| panel.read(cx).has_active_swarm()),
            "sub-agent thread view must hide Swarm tabs"
        );
        vcx.simulate_keystrokes("ctrl-3");
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel.read(cx).active_swarm_tab()),
            SwarmTab::Thread,
            "Ctrl+3 must not switch to Swarm Board in a sub-agent view"
        );

        controller.open("swarm-parent");
        settle(vcx);
        assert!(vcx.read(|cx| panel.read(cx).has_active_swarm()));

        let refused_commands: Arc<Mutex<Vec<SwarmCommand>>> = Arc::new(Mutex::new(Vec::new()));
        let refused_sink = Arc::clone(&refused_commands);
        controller.set_swarm_command_handler(Some(Arc::new(move |_, cmd| {
            refused_sink.lock().expect("refused").push(cmd.clone());
            Err("No matching active swarm found".to_owned())
        })));
        vcx.update(|window, cx| {
            overview.update(cx, |ov, cx| ov.submit_active_qa_fix(window, cx));
            board.update(cx, |b, cx| {
                b.composer.update(cx, |input, cx| {
                    input.set_value("Nudge 4px down", window, cx)
                });
                b.send_message(window, cx);
            });
        });
        settle(vcx);
        let refused = refused_commands.lock().expect("refused");
        assert!(
            matches!(
                refused.as_slice(),
                [SwarmCommand::PostMessage { to: None, body, .. }] if body == "Nudge 4px down"
            ),
            "a swarm left behind must not leave its fix or steer target to the next one: {refused:?}"
        );
        assert_eq!(
            vcx.read(|cx| board.read(cx).composer.read(cx).value().to_string()),
            "Nudge 4px down",
            "a refused message must return to the composer"
        );

        for builtin in [
            BuiltinTheme::Light,
            BuiltinTheme::Dark,
            BuiltinTheme::HighContrastWhite,
            BuiltinTheme::HighContrastBlack,
        ] {
            vcx.update(|_, cx| {
                apply_to_gpui(
                    "test",
                    builtin_resolved(builtin, &ThemePicks::default()),
                    cx,
                );
            });
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        }
    }

    struct OverlayHostRoot {
        dock: Entity<DockWorkspace>,
        overlay: Entity<hikari_shell::InlineOverlayHost>,
    }

    impl Render for OverlayHostRoot {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .flex_col()
                .size_full()
                .relative()
                .child(div().flex_1().min_h_0().w_full().child(self.dock.clone()))
                .child(self.overlay.clone())
        }
    }

    #[gpui::test]
    fn quick_action_popover_keyboard_flow_attaches_selection_and_preserves_retained_cache(
        cx: &mut TestAppContext,
    ) {
        use hikari_ai::workflows::QuickActionPresetId;
        use hikari_document::{DocumentId, LineId};
        use hikari_shell::{
            InlineOverlayHandle, InlineOverlayHost, QUICK_ACTIONS_OVERLAY_ID, QuickActionContext,
            QuickActionsHandle,
        };

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("quick-actions");
        let host = Arc::new(TestHost::new(Some(temp.0.to_str().unwrap())));
        let controller = build_ready_controller(host, temp.0.join("user"), cx);
        let initial_thread = controller.new_thread().expect("initial thread");

        let sibling_renders = Rc::new(Cell::new(0usize));
        let sibling_renders_for_panel = Rc::clone(&sibling_renders);
        let sibling_focus_slot: Rc<std::cell::RefCell<Option<FocusHandle>>> =
            Rc::new(std::cell::RefCell::new(None));
        let sibling_focus_for_panel = Rc::clone(&sibling_focus_slot);

        let overlay = cx.new(|_| InlineOverlayHost::new());
        cx.update(|cx| {
            cx.set_global(InlineOverlayHandle(overlay.clone()));
            crate::install_quick_actions(controller.clone(), cx);
        });

        let mut panel_slot: Option<Entity<AgentPanelView>> = None;
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| AgentPanelView::new(controller.clone(), window, cx));
            panel_slot = Some(panel.clone());
            let sibling = cx.new(|cx| {
                let focus = cx.focus_handle();
                *sibling_focus_for_panel.borrow_mut() = Some(focus.clone());
                SiblingPanel {
                    focus,
                    renders: Rc::clone(&sibling_renders_for_panel),
                }
            });
            let agent_entry =
                DockPanelEntry::new(DockPanelMeta::new(PANEL_AGENT, PANEL_AGENT), panel)
                    .with_self_cached(true);
            let sibling_entry =
                DockPanelEntry::new(DockPanelMeta::new("Sibling", "Sibling"), sibling);
            let catalog = PanelCatalog::new();
            catalog.insert(agent_entry.clone());
            catalog.insert(sibling_entry.clone());
            let agent_view = agent_entry.panel_view();
            let sibling_view = sibling_entry.panel_view();
            let dock_entity = cx.new(|cx| {
                DockWorkspace::new(
                    "quick-action-cache-test",
                    catalog,
                    move |area, window, cx| {
                        area.update(cx, |area, cx| {
                            let layout = DockLayout::h_split()
                                .child(DockLayout::tabs().panel_view(sibling_view, cx), None)
                                .child(DockLayout::tabs().panel_view(agent_view, cx), None);
                            area.set_center(layout, window, cx);
                        });
                        WorkspaceEnvelope::new("test", area.read(cx).dump(cx))
                    },
                    SideBarFrameState::with_defaults(&[], &[], 1280.0),
                    FloatingWindowConfig::default(),
                    window,
                    cx,
                )
            });
            OverlayHostRoot {
                dock: dock_entity,
                overlay: overlay.clone(),
            }
        });
        let panel = panel_slot.expect("agent panel mounted");
        let sibling_focus = sibling_focus_slot.borrow().clone().expect("sibling focus");

        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
        };
        vcx.simulate_resize(size(px(1280.0), px(640.0)));
        vcx.update(|window, cx| {
            window.focus(&sibling_focus, cx);
        });
        for _ in 0..4 {
            settle(vcx);
        }

        let quick_ctx = QuickActionContext {
            document_id: Some(DocumentId(7)),
            selected_line_ids: vec![LineId(11), LineId(42)],
            selected_lines_preview: vec![
                (LineId(11), "First selected line".to_owned()),
                (LineId(42), "Second selected line".to_owned()),
            ],
            active_line_id: Some(LineId(11)),
            playhead_ms: Some(12_340),
            anchor: Bounds::new(gpui::point(px(40.0), px(40.0)), size(px(160.0), px(22.0))),
            from_editor: false,
        };

        let cached_snapshot = |vcx: &VisualTestContext| {
            vcx.read(|cx| {
                let p = panel.read(cx);
                (
                    sibling_renders.get(),
                    p.timeline_view().read(cx).render_count(),
                    p.thread_rail_view().read(cx).render_count(),
                    p.header_view().read(cx).render_count(),
                    p.composer_sub_view().read(cx).render_count(),
                )
            })
        };

        vcx.update(|window, cx| {
            let qa = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            qa.open(quick_ctx.clone(), window, cx);
        });
        settle(vcx);
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| overlay.read(cx).active_id().map(str::to_owned)),
            Some(QUICK_ACTIONS_OVERLAY_ID.to_owned())
        );

        vcx.simulate_keystrokes("down");
        settle(vcx);
        let before_nav = cached_snapshot(vcx);
        vcx.simulate_keystrokes("down");
        settle(vcx);
        vcx.simulate_keystrokes("up");
        settle(vcx);
        vcx.simulate_keystrokes("up");
        settle(vcx);
        vcx.simulate_keystrokes("down");
        settle(vcx);
        assert_eq!(
            cached_snapshot(vcx),
            before_nav,
            "arrow navigation inside quick-action popover must not invalidate retained sibling or Agent panel caches"
        );
        vcx.simulate_keystrokes("escape");
        settle(vcx);
        settle(vcx);

        assert!(
            !vcx.read(|cx| overlay.read(cx).is_open()),
            "Esc must dismiss quick-action overlay"
        );
        let focus_restored = vcx.update(|window, _cx| sibling_focus.is_focused(window));
        assert!(
            focus_restored,
            "Esc must restore focus back to the previous panel without leaking focus"
        );
        let after_close = cached_snapshot(vcx);
        settle(vcx);
        settle(vcx);
        assert_eq!(
            cached_snapshot(vcx),
            after_close,
            "closed quick-action overlay must cause zero idle redraws"
        );

        let engine = controller.engine().expect("engine");
        assert!(engine.begin_session_stream(&initial_thread));

        vcx.update(|window, cx| {
            let qa = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            qa.open(quick_ctx.clone(), window, cx);
        });
        settle(vcx);
        vcx.simulate_keystrokes("down");
        settle(vcx);
        vcx.simulate_keystrokes("enter");
        settle(vcx);

        assert!(
            !vcx.read(|cx| overlay.read(cx).is_open()),
            "Enter dispatch must close quick-action overlay"
        );
        assert_eq!(controller.current(), initial_thread);
        assert_eq!(
            controller.thread().expect("active thread").workflow_mode,
            WorkflowMode::Honya
        );
        let queued = controller.queued_messages();
        assert_eq!(queued.len(), 1);
        assert!(
            queued[0]
                .text
                .contains(QuickActionPresetId::PolishWithHonya.default_prompt())
        );
        assert!(
            queued[0].attachments.iter().any(|att| {
                let meta = att.metadata.to_string();
                att.kind == "selection"
                    && att.label.contains("(2)")
                    && meta.contains("11")
                    && meta.contains("42")
            }),
            "exact selected LineIds must be attached: {:?}",
            queued[0].attachments
        );
        assert!(
            queued[0].attachments.iter().any(|att| {
                att.kind == "frame"
                    && att.label.contains("00:12.34")
                    && att.metadata.to_string().contains("12340")
            }),
            "active video playhead timestamp must be attached: {:?}",
            queued[0].attachments
        );

        vcx.update(|window, cx| {
            let qa = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            qa.open(quick_ctx.clone(), window, cx);
        });
        settle(vcx);
        vcx.simulate_keystrokes("down");
        settle(vcx);
        vcx.simulate_keystrokes("shift-enter");
        settle(vcx);
        let side_thread_1 = controller.current();
        assert_ne!(
            side_thread_1, initial_thread,
            "Shift+Enter must dispatch into a new side thread"
        );
        assert_eq!(
            controller.thread().expect("side thread").workflow_mode,
            WorkflowMode::Honya
        );

        let custom_popover = vcx.update(|window, cx| {
            let prev = Some(sibling_focus.clone());
            let pop = cx.new(|cx| {
                crate::QuickActionPopoverView::new(
                    controller.clone(),
                    quick_ctx.clone(),
                    prev,
                    window,
                    cx,
                )
            });
            pop.update(cx, |p, cx| {
                p.set_custom_instruction("Tighten honourifics", window, cx);
            });
            pop
        });
        vcx.update(|window, cx| {
            custom_popover.update(cx, |p, cx| {
                p.dismiss_without_focus_restore(window, cx);
            });
        });
        let stole_focus = vcx.update(|window, _cx| sibling_focus.is_focused(window));
        assert!(
            !stole_focus,
            "click-outside dismiss must not steal focus back to previous panel"
        );

        controller.open(&initial_thread);
        let queued_before_enter = controller.queued_messages().len();
        let threads_before_enter = controller.threads().len();
        vcx.update(|window, cx| {
            let qa = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            qa.open(quick_ctx.clone(), window, cx);
        });
        settle(vcx);
        for _ in 0..5 {
            vcx.simulate_keystrokes("down");
            settle(vcx);
        }
        vcx.simulate_input("Tighten honourifics");
        settle(vcx);
        vcx.simulate_keystrokes("enter");
        settle(vcx);
        assert!(
            !vcx.read(|cx| overlay.read(cx).is_open()),
            "Enter in focused custom_input must close overlay"
        );
        assert_eq!(
            controller.current(),
            initial_thread,
            "Enter in focused custom_input must stay on active thread"
        );
        assert_eq!(
            controller.threads().len(),
            threads_before_enter,
            "Enter in focused custom_input must not spawn extra threads"
        );
        assert_eq!(
            controller.queued_messages().len(),
            queued_before_enter + 1,
            "Enter in focused custom_input must dispatch exactly once (not double-dispatch)"
        );
        assert!(
            controller
                .queued_messages()
                .last()
                .expect("queued custom prompt")
                .text
                .contains("Tighten honourifics")
        );

        let threads_before_shift = controller.threads().len();
        vcx.update(|window, cx| {
            let qa = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            qa.open(quick_ctx, window, cx);
        });
        settle(vcx);
        for _ in 0..5 {
            vcx.simulate_keystrokes("down");
            settle(vcx);
        }
        vcx.simulate_input("Rewrite sign phrasing");
        settle(vcx);
        vcx.simulate_keystrokes("shift-enter");
        settle(vcx);
        assert!(
            !vcx.read(|cx| overlay.read(cx).is_open()),
            "Shift+Enter in focused custom_input must close overlay"
        );
        assert_ne!(
            controller.current(),
            initial_thread,
            "Shift+Enter in focused custom_input must create a new side thread"
        );
        assert_eq!(
            controller.threads().len(),
            threads_before_shift + 1,
            "Shift+Enter in focused custom_input must create exactly one side thread (not double-dispatch)"
        );
    }

    #[gpui::test]
    fn empty_state_workflows_slash_launch_and_manager_crud_persist_atomically(
        cx: &mut TestAppContext,
    ) {
        use hikari_ai::mentions::{ContextPayload, MentionKind};
        use hikari_ai::workflows::{BUILTIN_QC_CPS_OVERLAPS_ID, WorkflowScope, WorkflowTemplate};

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("workflows-ui");
        let user_dir = temp.0.join("user");
        let project_dir = temp.0.join("project");
        fs::create_dir_all(&user_dir).unwrap();
        fs::create_dir_all(&project_dir).unwrap();
        let host = Arc::new(TestHost::new(Some(project_dir.to_str().unwrap())));
        let controller = build_ready_controller(host, user_dir.clone(), cx);

        struct PanelWithDialogs {
            panel: Entity<AgentPanelView>,
            dialogs: Entity<hikari_shell::DialogHost>,
        }
        impl Render for PanelWithDialogs {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(self.panel.clone())
                    .child(self.dialogs.clone())
            }
        }
        let i18n = cx.update(|cx| {
            let entity = cx.new(|_| I18nEntity::new(hikari_i18n::I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });
        let (root, vcx) = cx.add_window_view(|window, cx| PanelWithDialogs {
            panel: cx.new(|cx| AgentPanelView::new(controller.clone(), window, cx)),
            dialogs: cx.new(|_| hikari_shell::DialogHost::new(i18n.clone())),
        });
        let (panel, dialogs) = vcx.read(|cx| {
            let root = root.read(cx);
            (root.panel.clone(), root.dialogs.clone())
        });
        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        settle(vcx);

        assert_eq!(controller.workflow_templates().len(), 4);

        let preserved_att = ContextAttachment {
            id: 1,
            kind: MentionKind::Selection,
            label: "@selection (1)".to_owned(),
            estimated_tokens: 10,
            payload: ContextPayload::Selection {
                document_id: Some(1),
                line_ids: vec![7],
                serialized: "#7: keep me".to_owned(),
            },
        };
        vcx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel
                    .composer_sub_view()
                    .update(cx, |c, cx| c.set_attachments(vec![preserved_att], cx));
                assert!(
                    panel
                        .launch_workflow_template("does-not-exist", window, cx)
                        .is_err()
                );
                assert_eq!(
                    panel.composer_sub_view().read(cx).attachments().len(),
                    1,
                    "failed workflow dispatch must preserve composer attachments"
                );
            });
        });

        let saved = controller
            .create_workflow_template(
                WorkflowScope::User,
                WorkflowTemplate {
                    id: "saved-swarm".to_owned(),
                    name: "Saved swarm".to_owned(),
                    description: String::new(),
                    workflow_mode: WorkflowMode::Swarm,
                    preferred_model: None,
                    skill_refs: vec!["episode-swarm".to_owned()],
                    prompt_template: "Translate the episode.".to_owned(),
                    swarm_preset: Some("episode-swarm".to_owned()),
                    built_in: false,
                    scope: WorkflowScope::User,
                },
            )
            .expect("user workflow");
        let active = controller.new_thread().expect("thread");
        let engine = controller.engine().expect("engine");
        assert!(engine.begin_session_stream(&active));
        let launched = vcx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.run_slash_command(&format!("/run {}", saved.id), window, cx)
            })
        });
        assert!(launched);
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| panel
                .read(cx)
                .composer_sub_view()
                .read(cx)
                .attachments()
                .len()),
            0,
            "successful workflow dispatch drains composer attachments"
        );

        let thread = controller.thread().expect("workflow thread");
        assert_eq!(thread.workflow_mode, WorkflowMode::Swarm);
        let queued = controller.queued_messages();
        assert_eq!(queued.len(), 1);
        assert!(queued[0].text.contains("[swarm:episode-swarm]"));
        assert!(
            queued[0]
                .attachments
                .iter()
                .any(|a| a.kind == "skill" && a.label.contains("episode-swarm"))
        );

        let opened = vcx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.run_slash_command("/workflows", window, cx)
            })
        });
        assert!(opened);
        settle(vcx);
        assert!(vcx.read(|cx| panel.read(cx).is_workflow_manager_open(cx)));
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some("agentWorkflowManager".to_owned())
        );
        assert_eq!(vcx.read(|cx| dialogs.read(cx).dialog_windows().len()), 1);

        vcx.update(|window, cx| {
            panel.update(cx, |panel, cx| panel.open_workflow_manager(window, cx));
        });
        settle(vcx);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).depth()),
            1,
            "opening Studio workflows twice must focus the existing window instead of spawning a duplicate"
        );

        let wf_dialog = vcx.read(|cx| {
            panel
                .read(cx)
                .workflow_manager_dialog
                .as_ref()
                .expect("workflow dialog open")
                .0
                .clone()
        });
        vcx.update(|window, cx| {
            wf_dialog.update(cx, |mgr, cx| {
                mgr.begin_create(WorkflowScope::Project, window, cx);
                assert!(mgr.save_form(cx).is_err());

                mgr.scope = WorkflowScope::Project;
                mgr.mode = WorkflowMode::Honya;
                mgr.set_form_values(
                    workflows::WorkflowFormDraft {
                        name: Some("Episode dialogue polish"),
                        desc: Some("Honya polish pass"),
                        model: Some("openai/gpt-test"),
                        skills: Some("episode-swarm"),
                        prompt: Some("Polish dialogue lines for consistency."),
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                let saved = mgr.save_form(cx).expect("save custom project workflow");
                assert_eq!(saved.id, "episode-dialogue-polish");

                mgr.begin_create(WorkflowScope::Project, window, cx);
                mgr.set_form_values(
                    workflows::WorkflowFormDraft {
                        name: Some("Episode dialogue polish"),
                        prompt: Some("Colliding slug must fail."),
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                assert!(
                    mgr.save_form(cx).is_err(),
                    "create must not silently overwrite an existing workflow slug"
                );
            });
        });
        settle(vcx);
        assert!(
            project_dir
                .join(".hikari/workflows/episode-dialogue-polish.json")
                .is_file()
        );
        assert_eq!(
            controller.resolve_model_value("openai/gpt-test").as_deref(),
            Some("openai\tgpt-test")
        );
        assert_eq!(
            controller.resolve_model_value("gpt-test").as_deref(),
            Some("openai\tgpt-test")
        );

        let dup = vcx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                assert!(
                    panel
                        .delete_workflow_from_ui(
                            WorkflowScope::BuiltIn,
                            BUILTIN_QC_CPS_OVERLAPS_ID,
                            cx,
                        )
                        .is_err()
                );
                panel
                    .duplicate_workflow_from_ui(BUILTIN_QC_CPS_OVERLAPS_ID, cx)
                    .expect("duplicate built-in")
            })
        });
        assert!(
            user_dir
                .join("presets/ai-workflows")
                .join(format!("{}.json", dup.id))
                .is_file()
        );

        vcx.update(|window, cx| {
            let existing = controller
                .workflow_template("episode-dialogue-polish")
                .expect("saved template");
            wf_dialog.update(cx, |mgr, cx| {
                mgr.begin_edit(&existing, window, cx);
                mgr.scope = WorkflowScope::User;
                mgr.set_form_values(
                    workflows::WorkflowFormDraft {
                        name: Some("Episode dialogue polish v2"),
                        ..Default::default()
                    },
                    window,
                    cx,
                );
                let updated = mgr
                    .save_form(cx)
                    .expect("edit custom workflow across scopes");
                assert_eq!(updated.name, "Episode dialogue polish v2");
                assert_eq!(updated.scope, WorkflowScope::User);
            });
            panel.update(cx, |panel, cx| {
                assert!(
                    !project_dir
                        .join(".hikari/workflows/episode-dialogue-polish.json")
                        .exists(),
                    "scope change during edit must remove old project file"
                );
                assert!(
                    user_dir
                        .join("presets/ai-workflows/episode-dialogue-polish.json")
                        .is_file()
                );
                panel
                    .delete_workflow_from_ui(WorkflowScope::User, "episode-dialogue-polish", cx)
                    .expect("delete custom workflow");
            });
        });
        assert!(
            !user_dir
                .join("presets/ai-workflows/episode-dialogue-polish.json")
                .exists()
        );
        assert!(
            controller
                .workflow_template("episode-dialogue-polish")
                .is_none()
        );

        vcx.update(|_, cx| {
            assert!(dialogs.update(cx, |host, cx| host.dismiss_escape(cx)));
        });
        settle(vcx);
        assert!(!vcx.read(|cx| panel.read(cx).is_workflow_manager_open(cx)));
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);

        let off_settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let off_store = cx.read(|cx| new_ai_settings_store(off_settings.read(cx)));
        off_store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, true)
            .expect("ai off");
        let off_features = AiFeatures::new(Arc::clone(&off_store), AiFeaturePorts::default());
        let off_ctrl =
            AgentController::new(off_features, off_store, Arc::new(TestHost::new(None)), None);
        assert!(
            off_ctrl
                .launch_workflow_template(BUILTIN_QC_CPS_OVERLAPS_ID, Vec::new(), false)
                .is_err(),
            "launch_workflow_template must return Err when engine is unavailable"
        );
        assert!(
            off_ctrl
                .dispatch_quick_action(hikari_ai::workflows::QuickActionDispatch {
                    preset: hikari_ai::workflows::QuickActionPresetId::TranslateSelection,
                    custom_instruction: String::new(),
                    document_id: None,
                    selected_line_ids: vec![1],
                    selected_lines_preview: Vec::new(),
                    playhead_ms: None,
                    new_side_thread: false,
                })
                .is_err(),
            "dispatch_quick_action must return Err when engine is unavailable"
        );
    }

    #[gpui::test]
    fn model_button_label_tracks_active_locale_and_reacts_to_live_switch(cx: &mut TestAppContext) {
        let i18n = cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
            let entity = cx.new(|_| I18nEntity::new(hikari_i18n::I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });
        let temp = TempDir::new("model-label-locale");
        let host = Arc::new(TestHost::new(Some("/shows/ep04")));
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        let controller = AgentController::new(features, store, host, Some(temp.0.clone()));
        let (agent, vcx) =
            cx.add_window_view(|window, cx| AgentPanelView::new(controller, window, cx));
        vcx.run_until_parked();

        let en_expected = vcx.read(|cx| i18n.read(cx).get("agent-choose-a-model").into_owned());
        let en_label = vcx.read(|cx| agent.read(cx).model_button_label(cx));
        assert_eq!(en_label, en_expected);

        let before_renders =
            vcx.read(|cx| agent.read(cx).composer_sub_view().read(cx).render_count());
        vcx.update(|_, cx| {
            assert!(i18n.update(cx, |e, cx| e.set_language("pl", cx)));
        });
        vcx.run_until_parked();

        let pl_expected = vcx.read(|cx| i18n.read(cx).get("agent-choose-a-model").into_owned());
        let pl_label = vcx.read(|cx| agent.read(cx).model_button_label(cx));
        assert_ne!(pl_expected, en_expected);
        assert_eq!(pl_label, pl_expected);
        let after_pl_renders =
            vcx.read(|cx| agent.read(cx).composer_sub_view().read(cx).render_count());
        assert!(after_pl_renders > before_renders);

        vcx.update(|_, cx| {
            i18n.update(cx, |e, cx| e.set_pseudo(hikari_i18n::Pseudo::Accents, cx));
        });
        vcx.run_until_parked();

        let pseudo_expected = vcx.read(|cx| i18n.read(cx).get("agent-choose-a-model").into_owned());
        let pseudo_label = vcx.read(|cx| agent.read(cx).model_button_label(cx));
        assert_ne!(pseudo_expected, pl_expected);
        assert_eq!(pseudo_label, pseudo_expected);
        let after_pseudo_renders =
            vcx.read(|cx| agent.read(cx).composer_sub_view().read(cx).render_count());
        assert!(after_pseudo_renders > after_pl_renders);
    }

    #[gpui::test]
    fn agent_panel_modal_dialogs_open_native_dialog_windows(cx: &mut TestAppContext) {
        struct Host {
            panel: Entity<AgentPanelView>,
            dialogs: Entity<hikari_shell::DialogHost>,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(self.panel.clone())
                    .child(self.dialogs.clone())
            }
        }

        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let temp = TempDir::new("agent-native-dialogs");
        let host = Arc::new(TestHost::new(Some("/shows/ep05")));
        let controller = build_ready_controller(host, temp.0.clone(), cx);
        let thread_id = controller.new_thread().expect("thread");
        controller.rename(&thread_id, "Original title");

        let i18n = cx.update(|cx| {
            let entity = cx.new(|_| I18nEntity::new(hikari_i18n::I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });
        let (root, vcx) = cx.add_window_view(|window, cx| Host {
            panel: cx.new(|cx| AgentPanelView::new(controller.clone(), window, cx)),
            dialogs: cx.new(|_| hikari_shell::DialogHost::new(i18n.clone())),
        });
        let (panel, dialogs) = vcx.read(|cx| {
            let root = root.read(cx);
            (root.panel.clone(), root.dialogs.clone())
        });
        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        settle(vcx);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.choose_mode("full", window, cx));
        });
        settle(vcx);
        assert!(vcx.read(|cx| panel.read(cx).is_full_access_prompt_open(cx)));
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert!(vcx.read(|cx| dialogs.read(cx).is_modal_open()));
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some("agentFullAccess".to_owned())
        );
        assert_eq!(vcx.read(|cx| dialogs.read(cx).dialog_windows().len()), 1);

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.choose_mode("full", window, cx));
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);

        vcx.update(|_, cx| {
            assert!(dialogs.update(cx, |host, cx| host.dismiss_escape(cx)));
        });
        settle(vcx);
        assert!(!vcx.read(|cx| panel.read(cx).is_full_access_prompt_open(cx)));
        assert_ne!(vcx.read(|cx| panel.read(cx).current_mode()), "full");

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.choose_mode("full", window, cx));
        });
        settle(vcx);
        let full_dialog = vcx.read(|cx| {
            panel
                .read(cx)
                .full_access_dialog
                .as_ref()
                .expect("full access dialog open")
                .0
                .clone()
        });
        vcx.update(|_, cx| {
            full_dialog.update(cx, |d, cx| {
                d.set_dont_warn(true, cx);
                d.confirm(cx);
            });
        });
        settle(vcx);
        assert!(!vcx.read(|cx| panel.read(cx).is_full_access_prompt_open(cx)));
        assert_eq!(vcx.read(|cx| panel.read(cx).current_mode()), "full");
        assert!(controller.full_access_warned());

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.start_rename(&thread_id, "Original title", window, cx);
                p.start_rename(&thread_id, "Original title", window, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some("agentRenameThread".to_owned())
        );
        vcx.update(|_, cx| {
            assert!(dialogs.update(cx, |host, cx| host.dismiss_escape(cx)));
        });
        settle(vcx);
        assert_eq!(controller.thread().expect("thread").title, "Original title");

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.start_rename(&thread_id, "Original title", window, cx);
            });
        });
        settle(vcx);
        let rename_dialog = vcx.read(|cx| {
            panel
                .read(cx)
                .rename_thread_dialog
                .as_ref()
                .expect("rename dialog open")
                .0
                .clone()
        });
        vcx.update(|window, cx| {
            rename_dialog.update(cx, |d, cx| {
                d.set_draft("Renamed Episode 5".to_owned(), window, cx);
                d.commit(cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert_eq!(
            controller.thread().expect("thread").title,
            "Renamed Episode 5"
        );

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.start_create_group_for_thread(&thread_id, window, cx);
                p.start_create_group_for_thread(&thread_id, window, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some("agentCreateGroup".to_owned())
        );
        let group_dialog = vcx.read(|cx| {
            panel
                .read(cx)
                .create_group_dialog
                .as_ref()
                .expect("create group dialog open")
                .0
                .clone()
        });
        let group_window = vcx.read(|cx| dialogs.read(cx).dialog_windows()[0]);
        let mut in_group_dialog = VisualTestContext::from_window(group_window, vcx);
        in_group_dialog.run_until_parked();
        in_group_dialog.update(|window, cx| {
            group_dialog.update(cx, |d, cx| {
                d.set_draft("Episode 05".to_owned(), window, cx);
            });
        });
        in_group_dialog.simulate_keystrokes("enter");
        in_group_dialog.run_until_parked();
        vcx.update(|_, cx| {
            group_dialog.update(cx, |d, cx| d.commit(cx));
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        let matching_groups: Vec<_> = controller
            .groups()
            .into_iter()
            .filter(|g| g.name == "Episode 05")
            .collect();
        assert_eq!(
            matching_groups.len(),
            1,
            "Enter or double-commit in CreateGroupDialogView must create exactly one group"
        );
        let group_id = matching_groups[0].id.clone();
        assert_eq!(
            controller
                .threads()
                .into_iter()
                .find(|t| t.id == thread_id)
                .and_then(|t| t.group_id),
            Some(group_id)
        );

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.request_delete_thread(&thread_id, "Renamed Episode 5", window, cx);
                p.request_delete_thread(&thread_id, "Renamed Episode 5", window, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some("agentDeleteThread".to_owned())
        );
        vcx.update(|_, cx| {
            assert!(dialogs.update(cx, |host, cx| host.dismiss_escape(cx)));
        });
        settle(vcx);
        assert!(controller.threads().iter().any(|t| t.id == thread_id));

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.request_delete_thread(&thread_id, "Renamed Episode 5", window, cx);
            });
        });
        settle(vcx);
        vcx.update(|_, cx| {
            assert!(panel.update(cx, |p, cx| p.confirm_delete(cx)));
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert!(!controller.threads().iter().any(|t| t.id == thread_id));
    }
}
