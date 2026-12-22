use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Pixels, Point, Render, ScrollHandle, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, accesskit, div, prelude::FluentBuilder as _, px,
    relative, size,
};
use gpui_component::input::{Enter as InputEnter, InputEvent, InputState, Textarea, TextareaState};
use hikari_ai::agent_controller::{
    AgentController, AgentPickerText, AttachedDoc, OpenThreadView, ThreadListItem,
};
use hikari_ai::model_picker::{ModelPickerRow, ModelPickerRowKind, ModelPickerTexts};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, Button, ButtonKind, ControlColours, ToolButton, ToolFill, focus_outline,
    tab_focused, theme_icon, with_tooltip,
};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity,
    I18nHandle, LastDirMemory, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    PanelDescriptor, PanelRegistration, SaveFileRequest, SettingsChanged, SettingsHandle, TextMenu,
    ToastHandle, ToastLevel, active_theme, colour_to_rgba,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};
use serde_json::Value;

use crate::{tr_bundled, tr_cx, tr_fmt_bundled, tr_fmt_cx};

mod answer;
mod component;
mod controller_events;
mod items;
mod menus;
mod popups;
mod sub_agent;
mod threads;
mod timeline;

use popups::{
    PopupAnchors, chip_remove_button, chooser_button, file_chip, mode_name_id, track_bounds,
};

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
const EXPORT_TOAST_TTL: Duration = Duration::from_secs(6);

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

pub fn format_approval_summary(item: &Value) -> String {
    let summary = item.get("summary").and_then(Value::as_str).unwrap_or("");
    if !summary.is_empty() {
        return summary.to_owned();
    }
    if let Some(tool) = item.get("tool").and_then(Value::as_str)
        && !tool.is_empty()
    {
        let mut args = FluentArgs::new();
        args.set("arg1", tool);
        return tr_fmt_bundled("agent-use", &args);
    }
    tr_bundled("agent-allow-this-action")
}

pub struct AgentPanelRegistration {
    controller: AgentController,
}

impl AgentPanelRegistration {
    pub fn new(controller: AgentController) -> Self {
        Self { controller }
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
        let entity = cx.new(|cx| AgentPanelView::new(controller, window, cx));
        DockPanelEntry::new(meta, entity)
    }
}

type OpenSettingsCb = Arc<dyn Fn(&str) + Send + Sync>;
type RestoreCheckpointCb = Arc<dyn Fn(i64) + Send + Sync>;

pub struct AgentPanelView {
    focus_handle: FocusHandle,
    controller: AgentController,
    composer: Entity<TextareaState>,
    composer_placeholder: SharedString,
    threads_list_open: bool,
    thread_search: Entity<InputState>,
    renaming_thread: Option<String>,
    rename: Entity<InputState>,
    confirm_delete_thread: Option<(String, String)>,
    model_picker_open: bool,
    model_search: Entity<InputState>,
    model_picker_current: usize,
    timeline_scroll: ScrollHandle,
    timeline_count: usize,
    timeline_thread: String,
    expanded: BTreeSet<(usize, u32)>,
    replying: Option<u64>,
    reply: Entity<InputState>,
    restore_checkpoint_cb: Option<RestoreCheckpointCb>,
    full_access_prompt: Option<bool>,
    anchors: Rc<PopupAnchors>,
    expanded_details: BTreeSet<u64>,
    answer: answer::AnswerState,
    proposal_focus: FocusHandle,
    proposal_wants_focus: bool,
    open_settings_cb: Option<OpenSettingsCb>,
    download: component::ComponentDownload,
    _controller_events: Task<()>,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
    _field_subs: [Subscription; 6],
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
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub = cx
            .try_global::<SettingsHandle>()
            .map(|h| h.0.clone())
            .map(|settings| cx.subscribe(&settings, |_, _, _: &SettingsChanged, cx| cx.notify()));
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, AGENT_COMPOSER_MAX_LINES)
                .submit_on_enter(true)
        });
        let [thread_search, rename, model_search, reply] =
            std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
        let focus_handle = cx.focus_handle();
        let _field_subs = [
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                if this.full_access_prompt.is_none() && this.confirm_delete_thread.is_none() {
                    this.focus_field(window, cx);
                }
            }),
            cx.subscribe_in(&composer, window, Self::on_composer_event),
            cx.subscribe_in(&thread_search, window, |_, _, _: &InputEvent, _, cx| {
                cx.notify()
            }),
            cx.subscribe_in(
                &rename,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.commit_rename(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &model_search,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.model_picker_current =
                            this.first_picker_item(0, true, cx).unwrap_or(0);
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => this.choose_picker_row(window, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
            cx.subscribe_in(&reply, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(ask) = this.replying
                {
                    this.send_reply(ask, this.reply_answer_for(ask), window, cx);
                }
            }),
        ];
        let _controller_events = controller_events::follow(&controller, window, cx);
        let download = component::ComponentDownload::new(controller.features());
        Self {
            focus_handle,
            controller,
            composer,
            composer_placeholder: SharedString::default(),
            threads_list_open: false,
            thread_search,
            renaming_thread: None,
            rename,
            confirm_delete_thread: None,
            model_picker_open: false,
            model_search,
            model_picker_current: 0,
            timeline_scroll: ScrollHandle::new(),
            timeline_count: 0,
            timeline_thread: String::new(),
            expanded: BTreeSet::new(),
            replying: None,
            reply,
            restore_checkpoint_cb: None,
            full_access_prompt: None,
            anchors: Rc::default(),
            expanded_details: BTreeSet::new(),
            answer: answer::AnswerState::default(),
            proposal_focus: cx.focus_handle(),
            proposal_wants_focus: false,
            open_settings_cb: None,
            download,
            _controller_events,
            _i18n_sub,
            _settings_sub,
            _field_subs,
        }
    }

    pub fn set_open_settings(&mut self, cb: Arc<dyn Fn(&str) + Send + Sync>) {
        self.open_settings_cb = Some(cb);
    }

    /// Shows "Restore checkpoint" under user messages and calls `cb` with the message's turn.
    pub fn set_restore_checkpoint(&mut self, cb: Arc<dyn Fn(i64) + Send + Sync>) {
        self.restore_checkpoint_cb = Some(cb);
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
        let q = self
            .thread_search
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let all = self.controller.threads();
        if q.is_empty() {
            return all;
        }
        all.into_iter()
            .filter(|t| {
                t.title.to_ascii_lowercase().contains(&q)
                    || t.files.iter().any(|f| f.to_ascii_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn items(&self) -> Vec<Value> {
        self.controller.items()
    }

    fn set_composer_text(&self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| {
            let end = text.len();
            composer.set_value(text, window, cx);
            composer.set_selected_range(end..end, cx);
        });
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
                self.answer.blur();
                let typed = composer.read(cx).value();
                if typed.ends_with('@') {
                    self.open_attach_menu(true, window, cx);
                } else if typed == "/" {
                    self.open_slash_menu(window, cx);
                }
            }
            InputEvent::Focus => self.answer.blur(),
            InputEvent::PressEnter { shift: false, .. } if !self.model_picker_open => {
                self.send_composer(window, cx);
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => {}
        }
        cx.notify();
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.full_access_prompt.take().is_some()
            || self.renaming_thread.take().is_some()
            || self.confirm_delete_thread.take().is_some()
            || self.replying.take().is_some()
        {
            self.focus_panel(window, cx);
            return true;
        }
        if self.answer.close_popups() {
            cx.notify();
            return true;
        }
        if std::mem::take(&mut self.model_picker_open) {
            self.focus_panel(window, cx);
            return true;
        }
        if self.composer_focused(window, cx) && self.controller.thread().is_some_and(|t| t.running)
        {
            self.controller.stop();
            return true;
        }
        if self.threads_list_open {
            if self.thread_search.read(cx).value().is_empty() {
                self.toggle_threads_list(window, cx);
            } else {
                clear(&self.thread_search, window, cx);
                cx.notify();
            }
            return true;
        }
        if self.in_sub_agent() {
            self.show_parent_thread(window, cx);
            return true;
        }
        false
    }

    fn focus_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on() || !self.controller.ready() {
            return;
        }
        if self.in_sub_agent() && !self.threads_list_open {
            return;
        }
        let field = if self.threads_list_open {
            self.thread_search.read(cx).focus_handle(cx)
        } else {
            self.composer.read(cx).focus_handle(cx)
        };
        window.focus(&field, cx);
    }

    fn toggle_threads_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.threads_list_open = !self.threads_list_open;
        self.focus_panel(window, cx);
    }

    pub fn is_threads_list_open(&self) -> bool {
        self.threads_list_open
    }

    fn start_rename(
        &mut self,
        thread_id: &str,
        current_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming_thread = Some(thread_id.to_owned());
        self.rename.update(cx, |rename, cx| {
            rename.set_value(current_title.to_owned(), window, cx);
            rename.select_all(window, cx);
            rename.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.rename.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return;
        }
        if let Some(id) = self.renaming_thread.take() {
            self.controller.rename(&id, &title);
            self.focus_panel(window, cx);
        }
    }

    fn send_reply(&mut self, ask: u64, answer: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply.read(cx).value();
        self.controller.answer(ask, answer, &text);
        self.replying = None;
        self.focus_panel(window, cx);
    }

    pub fn request_delete_thread(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        self.confirm_delete_thread = Some((id.to_owned(), title.to_owned()));
        cx.notify();
    }

    pub fn delete_confirmation_prompt(&self) -> Option<String> {
        self.confirm_delete_thread.as_ref().map(|(_, title)| {
            let mut args = FluentArgs::new();
            args.set("arg1", title.as_str());
            tr_fmt_bundled("agent-delete-46175a0d", &args)
        })
    }

    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((id, _)) = self.confirm_delete_thread.take() {
            self.controller.remove(&id);
            cx.notify();
            return true;
        }
        false
    }

    fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model_picker_open = true;
        clear(&self.model_search, window, cx);
        self.model_search
            .update(cx, |search, cx| search.focus(window, cx));
        for agent in self.controller.agents() {
            self.controller.load_agent_models(&agent.agent);
        }
        self.model_picker_current = self.first_picker_item(0, true, cx).unwrap_or(0);
        cx.notify();
    }

    pub fn current_mode(&self) -> String {
        self.controller
            .thread()
            .map(|t| t.mode)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "auto".to_owned())
    }

    pub fn is_full_access_prompt_open(&self) -> bool {
        self.full_access_prompt.is_some()
    }

    pub fn choose_mode(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        if mode == "full" && self.current_mode() != "full" && !self.controller.full_access_warned()
        {
            self.full_access_prompt = Some(false);
            window.focus(&self.focus_handle, cx);
        } else {
            self.controller.set_mode(mode);
        }
        cx.notify();
    }

    pub fn confirm_full_access(
        &mut self,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dont_warn) = self.full_access_prompt.take() else {
            return;
        };
        if accept {
            if dont_warn {
                self.controller.set_full_access_warned();
            }
            self.controller.set_mode("full");
        }
        self.focus_composer(window, cx);
    }

    pub fn choose_model(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        self.controller.set_model(value);
        self.model_picker_open = false;
        cx.notify();
    }

    fn first_picker_item(&self, from: usize, forward: bool, cx: &App) -> Option<usize> {
        let rows = self.model_picker_rows(cx);
        let selectable =
            |i: &usize| rows[*i].kind == ModelPickerRowKind::Item && rows[*i].item.is_some();
        if forward {
            (from..rows.len()).find(selectable)
        } else {
            (0..=from.min(rows.len().saturating_sub(1)))
                .rev()
                .find(selectable)
        }
    }

    fn move_picker_current(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = if forward {
            self.first_picker_item(self.model_picker_current + 1, true, cx)
        } else {
            self.model_picker_current
                .checked_sub(1)
                .and_then(|from| self.first_picker_item(from, false, cx))
        };
        if let Some(next) = next {
            self.model_picker_current = next;
            cx.notify();
        }
    }

    fn choose_picker_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .model_picker_rows(cx)
            .into_iter()
            .nth(self.model_picker_current)
            .and_then(|row| row.item)
        else {
            return;
        };
        if item
            .disabled
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty())
        {
            return;
        }
        match item.action.as_deref() {
            Some("retry") => {
                self.controller
                    .retry_agent_models(item.key.as_deref().unwrap_or_default());
                cx.notify();
            }
            Some(action) => {
                self.model_picker_open = false;
                let page = item.key.as_deref().unwrap_or(action).to_owned();
                self.open_settings(&page, hikari_settings::ids::AI_AGENT_MODELS, window, cx);
                cx.notify();
            }
            None => {
                if let Some(value) = item.value {
                    self.choose_model(&value, cx);
                    self.focus_composer(window, cx);
                }
            }
        }
    }

    fn open_settings(&self, page: &str, setting: &str, window: &mut Window, cx: &mut App) {
        if let Some(cb) = &self.open_settings_cb {
            cb(page);
            return;
        }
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

    fn focus_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |composer, cx| composer.focus(window, cx));
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let handled = if key == "escape" {
            self.handle_escape(window, cx)
        } else if key == "enter" && self.full_access_prompt.is_some() {
            self.confirm_full_access(false, window, cx);
            true
        } else if key == "enter" && self.confirm_delete_thread.take().is_some() {
            self.focus_panel(window, cx);
            true
        } else {
            mods.control
                && !mods.alt
                && match key {
                    "c" => self.copy_answer_selection(cx),
                    "a" => self.select_all_answer(cx),
                    _ => false,
                }
        };
        if handled {
            cx.stop_propagation();
        }
    }

    pub fn is_model_picker_open(&self) -> bool {
        self.model_picker_open
    }

    pub fn model_picker_rows(&self, cx: &App) -> Vec<ModelPickerRow> {
        let current = self
            .controller
            .thread()
            .map(|t| t.model)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| self.controller.default_model());
        self.controller.picker_items(
            &current,
            &self.model_search.read(cx).value(),
            model_picker_texts(cx),
            &|text| picker_text(text, cx),
        )
    }

    pub fn toggle_details(&mut self, ask_id: u64, cx: &mut Context<Self>) {
        if !self.expanded_details.remove(&ask_id) {
            self.expanded_details.insert(ask_id);
        }
        cx.notify();
    }

    pub fn details_expanded(&self, ask_id: u64) -> bool {
        self.expanded_details.contains(&ask_id)
    }

    fn send_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value();
        let text = text.trim();
        if text.is_empty() || !self.controller.ready() || self.in_sub_agent() {
            return;
        }
        if !self.run_slash_command(text, window, cx) {
            self.controller.send(text);
        }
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
        self.composer
            .update(cx, |field, cx| field.set_placeholder(composer, window, cx));
        for (field, text) in [
            (&self.thread_search, "agent-search-threads"),
            (&self.rename, "agent-thread-name"),
            (&self.model_search, "agent-search-models"),
            (&self.reply, "agent-what-should-it-do-instead"),
        ] {
            let text = tr_cx(cx, text);
            field.update(cx, |field, cx| field.set_placeholder(text, window, cx));
        }
    }

    pub fn model_button_label(&self) -> String {
        if let Some(t) = self.controller.thread()
            && !t.model_text.is_empty()
        {
            return t.model_text;
        }
        let default = self.controller.default_model_text();
        if !default.is_empty() {
            return default;
        }
        tr_bundled("agent-choose-a-model")
    }
}

impl Render for AgentPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = theme.roles;

        if !self.on() {
            return render_ai_off_card(window, cx).into_any_element();
        }
        self.refresh_placeholders(window, cx);
        let ready = self.controller.ready();

        let open_thread = self.controller.thread();
        let in_sub_agent = open_thread.as_ref().is_some_and(|t| t.child.is_some());
        let mode = self.current_mode();
        let title_text = if self.threads_list_open {
            tr_cx(cx, "agent-threads")
        } else {
            open_thread
                .as_ref()
                .filter(|t| !t.title.is_empty())
                .map_or_else(
                    || tr_cx(cx, "agent-new-thread"),
                    |t| SharedString::from(t.title.clone()),
                )
        };
        let attached = open_thread
            .as_ref()
            .map(|t| t.attached.clone())
            .unwrap_or_default();
        let (shown_chips, hidden_chips) = visible_file_chips(&attached);

        let colours = ControlColours::active(cx);
        let header = div()
            .id("agentHeader")
            .flex_none()
            .h(px(AGENT_HEADER_HEIGHT_PX))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .px(px(4.0))
            .when(ready && in_sub_agent && !self.threads_list_open, |d| {
                d.child(self.render_parent_button(cx))
            })
            .children((ready && !in_sub_agent).then(|| {
                ToolButton::new("agentThreadsButton", "history", tr_cx(cx, "agent-threads"))
                    .checked(self.threads_list_open)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_threads_list(window, cx);
                    }))
            }))
            .child(
                div()
                    .id("agentTitle")
                    .flex_1()
                    .min_w_0()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(title_text),
            )
            .when(
                !self.threads_list_open && mode == "full" && open_thread.is_some(),
                |d| {
                    d.child(threads::chip(
                        tr_cx(cx, "agent-full-access"),
                        roles.danger(),
                    ))
                },
            )
            .when(ready && !self.threads_list_open && !in_sub_agent, |d| {
                let has_thread = open_thread.is_some();
                d.child(
                    div()
                        .relative()
                        .child(track_bounds(&self.anchors, |a| &a.thread_menu))
                        .child(
                            ToolButton::new(
                                "agentThreadMenuButton",
                                "panel-menu",
                                tr_cx(cx, "workspace-more-options"),
                            )
                            .disabled(!has_thread)
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| {
                                    this.open_thread_menu(window, cx);
                                },
                            )),
                        ),
                )
            })
            .children(ready.then(|| {
                ToolButton::new("agentNewThread", "add", tr_cx(cx, "agent-new-thread")).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.controller.new_thread();
                        this.threads_list_open = false;
                        this.focus_composer(window, cx);
                    }),
                )
            }));

        let body = if !ready {
            self.render_no_provider(window, cx)
        } else if self.threads_list_open {
            self.render_threads_view(cx)
        } else {
            self.render_timeline(window, cx)
        };
        let ready_timeline = !self.threads_list_open && ready;
        let compact_offer = open_thread
            .as_ref()
            .filter(|_| ready_timeline && !in_sub_agent)
            .and_then(|t| self.render_compact_offer(t, window, cx));
        let queued = open_thread
            .as_ref()
            .filter(|_| ready_timeline && !in_sub_agent)
            .and_then(|t| self.render_queued(t, window, cx));
        let meter = (ready_timeline && self.controller.cost_meter())
            .then(|| {
                open_thread
                    .as_ref()
                    .map(|t| self.render_meter(t, window, cx))
            })
            .flatten();

        let component_strip = self.render_component_strip(window, cx);
        let sub_agent = open_thread
            .as_ref()
            .filter(|_| ready_timeline)
            .and_then(|thread| Some((thread, thread.child.as_ref()?)));
        let sub_agent_banner =
            sub_agent.map(|(_, child)| self.render_sub_agent_banner(child, window, cx));
        let sub_agent_footer =
            sub_agent.map(|(thread, child)| self.render_sub_agent_footer(thread, child, cx));
        let project_instructions = open_thread
            .as_ref()
            .is_some_and(|t| ready_timeline && t.project_instructions)
            .then(|| self.render_project_instructions(window, cx));

        let active_title = self.controller.active_title();
        let show_chips = !active_title.is_empty() || !attached.is_empty();
        let mut chips_row = div().flex().flex_row_for(dir).flex_wrap().gap(px(4.0));
        if !active_title.is_empty() {
            let note = attached.is_empty().then(|| tr_cx(cx, "agent-active-tab"));
            chips_row = chips_row.child(file_chip(
                "agentActiveTab",
                active_title,
                note,
                true,
                window,
                cx,
            ));
        }
        for chip in shown_chips {
            let doc_id = chip.id;
            chips_row = chips_row.child(
                file_chip(
                    ("agentChip", doc_id as usize),
                    chip.title.clone(),
                    None,
                    false,
                    window,
                    cx,
                )
                .pr(px(2.0))
                .child(
                    chip_remove_button(&chip.title, window, cx).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.focus_composer(window, cx);
                            this.controller.detach(doc_id);
                            cx.notify();
                        },
                    )),
                ),
            );
        }
        if hidden_chips > 0 {
            let mut args = FluentArgs::new();
            args.set("count", hidden_chips as i64);
            chips_row = chips_row.child(
                div()
                    .id("agentMoreFiles")
                    .role(accesskit::Role::Button)
                    .aria_label(tr_fmt_cx(cx, "agent-more-attached-file-s", &args))
                    .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .child(tr_fmt_cx(cx, "agent-more", &args))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_attach_menu(false, window, cx);
                    })),
            );
        }

        let composer_focus = self.composer.read(cx).focus_handle(cx);
        let composer_menu = TextMenu::new(&self.composer, window, cx);
        let composer_focused = composer_focus.is_focused(window) && !composer_menu.is_open(cx);
        let composer_border = if composer_focused {
            colour_to_rgba(roles.accent())
        } else {
            colour_to_rgba(roles.control())
        };
        let can_attach = ready && !self.controller.attachable().is_empty();
        let running = open_thread.as_ref().is_some_and(|t| t.running);
        let has_text = ready && !self.composer.read(cx).value().trim().is_empty();
        let stops = running && !has_text;
        let send_enabled = running || has_text;
        let composer_ink = if ready {
            roles.text()
        } else {
            roles.disabled()
        };
        let composer_field = Textarea::new(&self.composer)
            .appearance(false)
            .disabled(!ready)
            .aria_label(tr_cx(cx, "agent-message"))
            .px(px(0.0))
            .py(px(0.0))
            .text_size(px(BODY_TEXT))
            .selection_colors(
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.on_accent()),
            )
            .text_color(colour_to_rgba(composer_ink));
        let send = if stops {
            ToolButton::new("agentStop", "media-stop", tr_cx(cx, "agent-stop"))
                .fill(ToolFill::Raised)
        } else {
            ToolButton::new("agentSend", "ai-send", tr_cx(cx, "agent-send")).fill(ToolFill::Accent)
        };
        let send = send.disabled(!send_enabled).on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                if stops {
                    this.controller.stop();
                    cx.notify();
                } else {
                    this.send_composer(window, cx);
                }
            },
        ));

        let mode_ink = if !ready {
            colour_to_rgba(roles.disabled())
        } else if mode == "full" {
            colour_to_rgba(roles.danger())
        } else {
            colour_to_rgba(roles.text())
        };
        let model = SharedString::from(self.model_button_label());
        let button_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .child(
                ToolButton::new("agentAttach", "attach", tr_cx(cx, "agent-attach-a-file"))
                    .disabled(!can_attach)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_attach_menu(false, window, cx);
                    })),
            )
            .child(
                with_tooltip(
                    chooser_button(
                        "agentModelButton",
                        model.clone(),
                        colour_to_rgba(composer_ink),
                        window,
                        cx,
                    )
                    .aria_label(tr_cx(cx, "agent-model"))
                    .aria_description(model),
                    Some(tr_cx(cx, "agent-model")),
                )
                .child(track_bounds(&self.anchors, |a| &a.model))
                .when(ready, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_model_picker(window, cx);
                    }))
                }),
            )
            .child(
                chooser_button(
                    "agentModeButton",
                    tr_cx(cx, mode_name_id(&mode)),
                    mode_ink,
                    window,
                    cx,
                )
                .child(track_bounds(&self.anchors, |a| &a.mode))
                .when(ready, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_mode_menu(window, cx);
                    }))
                }),
            )
            .child(div().flex_1())
            .child(send);

        let mut composer = div()
            .id("agentComposer")
            .when(running, |d| {
                d.key_context(hikari_shell::TAKES_ESCAPE_KEY_CONTEXT)
            })
            .child(composer_field);
        if ready {
            composer = composer_menu.attach(composer, cx);
        }
        let composer_box = div()
            .id("agentComposerBox")
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .m(px(8.0))
            .rounded(px(AGENT_COMPOSER_RADIUS_PX))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(composer_border)
            .when(
                composer_focused && tab_focused(&composer_focus, window, cx),
                |d| d.child(focus_outline(AGENT_COMPOSER_RADIUS_PX, 1.0, &colours)),
            )
            .child(track_bounds(&self.anchors, |a| &a.composer))
            .when(show_chips, |d| d.child(chips_row))
            .child(composer)
            .child(button_row);

        let full_access_prompt = self.full_access_prompt;
        let delete_title = self
            .confirm_delete_thread
            .as_ref()
            .map(|(_, title)| title.clone());
        div()
            .id("agentView")
            .relative()
            .track_focus(&self.focus_handle)
            .on_action(|_: &InputEnter, _, _| {})
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .type_role(TypeRole::BODY, cx)
            .line_height(relative(1.22))
            .bg(colour_to_rgba(roles.field()))
            .text_color(colour_to_rgba(roles.text()))
            .child(track_bounds(&self.anchors, |a| &a.panel))
            .child(header)
            .children(component_strip)
            .children(sub_agent_banner)
            .children(project_instructions)
            .child(body)
            .children(compact_offer)
            .children(queued)
            .children(meter)
            .children(sub_agent_footer)
            .when(!ready || !(self.threads_list_open || in_sub_agent), |d| {
                d.child(composer_box)
            })
            .when(self.model_picker_open, |d| {
                d.child(self.render_model_picker(window, cx))
            })
            .when(self.renaming_thread.is_some(), |d| {
                d.child(self.render_rename_prompt(window, cx))
            })
            .when_some(delete_title, |d, title| {
                d.child(self.render_delete_prompt(&title, window, cx))
            })
            .when_some(full_access_prompt, |d, dont_warn| {
                d.child(self.render_full_access_prompt(dont_warn, window, cx))
            })
            .children(self.render_citation_hover(window, cx))
            .into_any_element()
    }
}

fn model_picker_texts(cx: &App) -> ModelPickerTexts {
    let tr = |id| tr_cx(cx, id).to_string();
    ModelPickerTexts {
        recent: tr("agent-recent"),
        agent_default: tr("agent-agent-default"),
        loading: tr("agent-loading-models"),
        failed: tr("agent-couldn-t-load-models"),
        retry: tr("agent-try-again"),
        settings: tr("agent-settings-ai"),
        current: tr("agent-current-model"),
    }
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

fn render_ai_off_card(window: &Window, cx: &mut Context<AgentPanelView>) -> impl IntoElement {
    let roles = active_theme(cx).roles;
    let turn_on = Button::new("agentTurnOnAi", tr_cx(cx, "agent-turn-on-ai-9c04d45d"))
        .kind(ButtonKind::Highlighted)
        .on_click(|_, _window, cx| {
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                settings.update(cx, |settings, cx| {
                    let _ = settings.set(hikari_settings::ids::AI_OFF, false, cx);
                });
            }
        });
    div()
        .id("agentPanelOff")
        .size_full()
        .p(px(12.0))
        .type_role(TypeRole::BODY, cx)
        .child(
            div()
                .id("agentAiOffCard")
                .w_full()
                .px(px(12.0))
                .py(px(8.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .rounded(px(ThemeMetrics::POPUP_RADIUS))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(theme_icon("ai-assistant", 14.0, true, window, cx))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr_cx(cx, "agent-ai-is-off")),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_cx(cx, "agent-turn-it-on-to-use")),
                )
                .child(div().flex().child(turn_on)),
        )
}
