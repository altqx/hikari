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
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px, relative, size,
};
use hikari_ai::agent_controller::{AgentController, AttachedDoc, OpenThreadView, ThreadListItem};
use hikari_ai::model_picker::{ModelPickerRow, ModelPickerRowKind};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_shell::qt_controls::{
    icon as qt_icon, primary_button, qt_darker, tinted_icon, tool_button,
};
use hikari_shell::{
    CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity,
    I18nHandle, LastDirMemory, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    PanelDescriptor, PanelRegistration, SaveFileRequest, SettingsChanged, SettingsHandle,
    ToastHandle, ToastLevel, active_theme, colour_to_rgba,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use crate::{tr_bundled, tr_cx, tr_fmt_bundled, tr_fmt_cx};

mod answer;
mod items;
mod popups;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerFocusOrigin {
    None,
    Mouse,
    Keyboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPanelFocus {
    Panel,
    Composer,
    Proposal,
    ScriptReply,
    ThreadsList,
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
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let controller = self.controller.clone();
        let entity = cx.new(|cx| AgentPanelView::new(controller, cx));
        DockPanelEntry::new(meta, entity)
    }
}

type OpenSettingsCb = Arc<dyn Fn(&str) + Send + Sync>;
type RestoreCheckpointCb = Arc<dyn Fn(i64) + Send + Sync>;

pub struct AgentPanelView {
    focus_handle: FocusHandle,
    controller: AgentController,
    composer_text: String,
    composer_focus_origin: ComposerFocusOrigin,
    panel_focus: AgentPanelFocus,
    threads_list_open: bool,
    thread_search: String,
    renaming_thread: Option<String>,
    rename_draft: String,
    confirm_delete_thread: Option<(String, String)>,
    model_picker_open: bool,
    model_picker_filter: String,
    mode_menu_open: bool,
    attach_menu_open: bool,
    model_picker_current: usize,
    thread_menu_open: bool,
    timeline_scroll: ScrollHandle,
    timeline_count: usize,
    timeline_thread: String,
    expanded: BTreeSet<(usize, u32)>,
    replying: Option<u64>,
    reply_draft: String,
    restore_checkpoint_cb: Option<RestoreCheckpointCb>,
    full_access_prompt: Option<bool>,
    anchors: Rc<PopupAnchors>,
    expanded_details: BTreeSet<u64>,
    answer: answer::AnswerState,
    open_settings_cb: Option<OpenSettingsCb>,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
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
    pub fn new(controller: AgentController, cx: &mut Context<Self>) -> Self {
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub = cx
            .try_global::<SettingsHandle>()
            .map(|h| h.0.clone())
            .map(|settings| cx.subscribe(&settings, |_, _, _: &SettingsChanged, cx| cx.notify()));
        Self {
            focus_handle: cx.focus_handle(),
            controller,
            composer_text: String::new(),
            composer_focus_origin: ComposerFocusOrigin::None,
            panel_focus: AgentPanelFocus::Panel,
            threads_list_open: false,
            thread_search: String::new(),
            renaming_thread: None,
            rename_draft: String::new(),
            confirm_delete_thread: None,
            model_picker_open: false,
            model_picker_filter: String::new(),
            mode_menu_open: false,
            attach_menu_open: false,
            model_picker_current: 0,
            thread_menu_open: false,
            timeline_scroll: ScrollHandle::new(),
            timeline_count: 0,
            timeline_thread: String::new(),
            expanded: BTreeSet::new(),
            replying: None,
            reply_draft: String::new(),
            restore_checkpoint_cb: None,
            full_access_prompt: None,
            anchors: Rc::default(),
            expanded_details: BTreeSet::new(),
            answer: answer::AnswerState::default(),
            open_settings_cb: None,
            _i18n_sub,
            _settings_sub,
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

    pub fn filtered_threads(&self) -> Vec<ThreadListItem> {
        let q = self.thread_search.trim().to_ascii_lowercase();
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

    pub fn set_composer_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.composer_text = text.into();
        cx.notify();
    }

    pub fn composer_text(&self) -> &str {
        &self.composer_text
    }

    pub fn focus_composer(&mut self, origin: ComposerFocusOrigin, cx: &mut Context<Self>) {
        self.composer_focus_origin = origin;
        self.panel_focus = AgentPanelFocus::Composer;
        cx.notify();
    }

    pub fn shows_composer_focus_ring(&self) -> bool {
        self.panel_focus == AgentPanelFocus::Composer
            && self.composer_focus_origin == ComposerFocusOrigin::Keyboard
    }

    pub fn panel_focus(&self) -> AgentPanelFocus {
        self.panel_focus
    }

    pub fn on_proposal_arrived(&mut self, cx: &mut Context<Self>) {
        if self.panel_focus != AgentPanelFocus::Composer {
            self.panel_focus = AgentPanelFocus::Proposal;
            cx.notify();
        }
    }

    pub fn focus_script_reply(&mut self, cx: &mut Context<Self>) {
        self.panel_focus = AgentPanelFocus::ScriptReply;
        cx.notify();
    }

    pub fn handle_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.full_access_prompt.take().is_some()
            || self.renaming_thread.take().is_some()
            || self.confirm_delete_thread.take().is_some()
        {
            cx.notify();
            return true;
        }
        if self.answer.close_popups() {
            cx.notify();
            return true;
        }
        if self.thread_menu_open
            || self.model_picker_open
            || self.mode_menu_open
            || self.attach_menu_open
        {
            self.thread_menu_open = false;
            self.model_picker_open = false;
            self.mode_menu_open = false;
            self.attach_menu_open = false;
            cx.notify();
            return true;
        }
        if self.replying.take().is_some() {
            self.reply_draft.clear();
            cx.notify();
            return true;
        }
        if self.threads_list_open {
            if !self.thread_search.is_empty() {
                self.thread_search.clear();
            } else {
                self.threads_list_open = false;
                self.panel_focus = AgentPanelFocus::Panel;
            }
            cx.notify();
            return true;
        }
        if self.panel_focus == AgentPanelFocus::ScriptReply {
            self.panel_focus = AgentPanelFocus::Composer;
            cx.notify();
            return true;
        }
        false
    }

    pub fn open_threads_list(&mut self, cx: &mut Context<Self>) {
        self.threads_list_open = true;
        self.panel_focus = AgentPanelFocus::ThreadsList;
        cx.notify();
    }

    pub fn toggle_threads_list(&mut self, cx: &mut Context<Self>) {
        if self.threads_list_open {
            self.threads_list_open = false;
            self.panel_focus = AgentPanelFocus::Panel;
            cx.notify();
        } else {
            self.open_threads_list(cx);
        }
    }

    pub fn is_threads_list_open(&self) -> bool {
        self.threads_list_open
    }

    pub fn set_thread_search(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.thread_search = query.into();
        cx.notify();
    }

    pub fn start_rename(&mut self, thread_id: &str, current_title: &str, cx: &mut Context<Self>) {
        self.renaming_thread = Some(thread_id.to_owned());
        self.rename_draft = current_title.to_owned();
        cx.notify();
    }

    pub fn set_rename_draft(&mut self, draft: impl Into<String>, cx: &mut Context<Self>) {
        self.rename_draft = draft.into();
        cx.notify();
    }

    pub fn commit_rename(&mut self, cx: &mut Context<Self>) -> bool {
        let trimmed = self.rename_draft.trim().to_owned();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(id) = self.renaming_thread.take() {
            self.controller.rename(&id, &trimmed);
            self.rename_draft.clear();
            cx.notify();
            return true;
        }
        false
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

    pub fn open_model_picker(&mut self, cx: &mut Context<Self>) {
        self.mode_menu_open = false;
        self.attach_menu_open = false;
        self.model_picker_open = true;
        self.model_picker_filter.clear();
        for agent in self.controller.agents() {
            self.controller.load_agent_models(&agent.agent);
        }
        self.model_picker_current = self.first_picker_item(0, true).unwrap_or(0);
        cx.notify();
    }

    pub fn is_mode_menu_open(&self) -> bool {
        self.mode_menu_open
    }

    pub fn open_mode_menu(&mut self, cx: &mut Context<Self>) {
        self.model_picker_open = false;
        self.attach_menu_open = false;
        self.mode_menu_open = true;
        cx.notify();
    }

    pub fn is_attach_menu_open(&self) -> bool {
        self.attach_menu_open
    }

    pub fn open_attach_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.controller.attachable().is_empty() {
            return false;
        }
        self.model_picker_open = false;
        self.mode_menu_open = false;
        self.attach_menu_open = true;
        cx.notify();
        true
    }

    pub fn toggle_attached(&mut self, document: u64, cx: &mut Context<Self>) {
        let attached = self
            .controller
            .thread()
            .is_some_and(|t| t.attached.iter().any(|a| a.id == document));
        if attached {
            self.controller.detach(document);
        } else {
            self.controller.attach(document);
        }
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

    pub fn choose_mode(&mut self, mode: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.mode_menu_open = false;
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        if mode == "full" && self.current_mode() != "full" && !self.controller.full_access_warned()
        {
            self.full_access_prompt = Some(false);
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
        self.focus_composer_in(window, cx);
    }

    pub fn choose_model(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.controller.thread().is_none() {
            self.controller.new_thread();
        }
        self.controller.set_model(value);
        self.model_picker_open = false;
        cx.notify();
    }

    fn first_picker_item(&self, from: usize, forward: bool) -> Option<usize> {
        let rows = self.model_picker_rows();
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
            self.first_picker_item(self.model_picker_current + 1, true)
        } else {
            self.model_picker_current
                .checked_sub(1)
                .and_then(|from| self.first_picker_item(from, false))
        };
        if let Some(next) = next {
            self.model_picker_current = next;
            cx.notify();
        }
    }

    fn choose_picker_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .model_picker_rows()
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
                    self.focus_composer_in(window, cx);
                }
            }
        }
    }

    fn set_picker_filter_text(&mut self, filter: String, cx: &mut Context<Self>) {
        self.model_picker_filter = filter;
        self.model_picker_current = self.first_picker_item(0, true).unwrap_or(0);
        cx.notify();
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

    fn focus_composer_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.answer.blur();
        self.focus_composer(ComposerFocusOrigin::Mouse, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if key == "escape" {
            if self.handle_escape(cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.full_access_prompt.is_some() {
            if key == "enter" {
                self.confirm_full_access(false, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.confirm_delete_thread.is_some() {
            if key == "enter" {
                self.confirm_delete_thread = None;
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if self.renaming_thread.is_some() {
            match key {
                "enter" => {
                    self.commit_rename(cx);
                }
                "backspace" => {
                    self.rename_draft.pop();
                }
                _ => match event.keystroke.key_char.as_deref() {
                    Some(typed) if !mods.control && !mods.alt && !mods.platform => {
                        self.rename_draft.push_str(typed);
                    }
                    _ => return,
                },
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.model_picker_open {
            let mut filter = self.model_picker_filter.clone();
            match key {
                "up" => self.move_picker_current(false, cx),
                "down" => self.move_picker_current(true, cx),
                "enter" if !mods.modified() => self.choose_picker_row(window, cx),
                "backspace" => {
                    filter.pop();
                    self.set_picker_filter_text(filter, cx);
                }
                _ => match event.keystroke.key_char.as_deref() {
                    Some(typed) if !mods.control && !mods.alt && !mods.platform => {
                        filter.push_str(typed);
                        self.set_picker_filter_text(filter, cx);
                    }
                    _ => return,
                },
            }
            cx.stop_propagation();
            return;
        }
        if self.mode_menu_open || self.attach_menu_open || self.thread_menu_open {
            return;
        }
        if mods.control && !mods.alt && key == "c" && self.copy_answer_selection(cx) {
            cx.stop_propagation();
            return;
        }
        if mods.control && !mods.alt && key == "a" && self.select_all_answer(cx) {
            cx.stop_propagation();
            return;
        }
        if let Some(ask) = self.replying {
            match key {
                "enter" if !mods.modified() => {
                    let text = std::mem::take(&mut self.reply_draft);
                    self.controller
                        .answer(ask, self.reply_answer_for(ask), &text);
                    self.replying = None;
                }
                "backspace" => {
                    self.reply_draft.pop();
                }
                _ => match event.keystroke.key_char.as_deref() {
                    Some(typed) if !mods.control && !mods.alt && !mods.platform => {
                        self.reply_draft.push_str(typed);
                    }
                    _ => return,
                },
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.threads_list_open {
            let mut query = self.thread_search.clone();
            match key {
                "backspace" => {
                    query.pop();
                }
                _ => match event.keystroke.key_char.as_deref() {
                    Some(typed) if !mods.control && !mods.alt && !mods.platform => {
                        query.push_str(typed);
                    }
                    _ => return,
                },
            }
            self.set_thread_search(query, cx);
            cx.stop_propagation();
            return;
        }
        if self.panel_focus != AgentPanelFocus::Composer {
            return;
        }
        match key {
            "enter" if mods.shift => self.composer_text.push('\n'),
            "enter" if !mods.modified() => {
                if !self.composer_text.trim().is_empty() {
                    self.send_composer(cx);
                }
            }
            "backspace" => {
                self.composer_text.pop();
            }
            _ => match event.keystroke.key_char.as_deref() {
                Some(typed) if !mods.control && !mods.alt && !mods.platform => {
                    self.answer.blur();
                    self.composer_text.push_str(typed);
                    if typed == "@" {
                        self.open_attach_menu(cx);
                    }
                }
                _ => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub fn is_model_picker_open(&self) -> bool {
        self.model_picker_open
    }

    pub fn set_model_picker_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.model_picker_filter = filter.into();
        cx.notify();
    }

    pub fn model_picker_rows(&self) -> Vec<ModelPickerRow> {
        let current = self
            .controller
            .thread()
            .map(|t| t.model)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| self.controller.default_model());
        self.controller
            .picker_items(&current, &self.model_picker_filter)
    }

    pub fn pick_top_model_match(&mut self, cx: &mut Context<Self>) -> bool {
        for row in self.model_picker_rows() {
            if let Some(item) = row.item
                && item.disabled.is_none()
            {
                if let Some(val) = item.value {
                    self.choose_model(&val, cx);
                    return true;
                }
                if item.action.as_deref() == Some("settings") {
                    if let Some(cb) = &self.open_settings_cb {
                        cb("ai");
                    }
                    self.model_picker_open = false;
                    cx.notify();
                    return true;
                }
            }
        }
        false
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

    pub fn send_composer(&mut self, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.composer_text);
        self.controller.send(&text);
        cx.notify();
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
        if self.controller.ready() {
            tr_bundled("agent-choose-a-model")
        } else {
            tr_bundled("agent-settings-ai")
        }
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

        let open_thread = self.controller.thread();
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

        let header = div()
            .id("agentHeader")
            .flex_none()
            .h(px(AGENT_HEADER_HEIGHT_PX))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .px(px(4.0))
            .child(
                tool_button(
                    "agentThreadsButton",
                    "history",
                    self.threads_list_open,
                    true,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.toggle_threads_list(cx);
                })),
            )
            .child(
                div()
                    .id("agentTitle")
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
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
            .when(!self.threads_list_open, |d| {
                let has_thread = open_thread.is_some();
                d.child(
                    div()
                        .relative()
                        .child(track_bounds(&self.anchors, |a| &a.thread_menu))
                        .child(
                            tool_button(
                                "agentThreadMenuButton",
                                "panel-menu",
                                false,
                                has_thread,
                                window,
                                cx,
                            )
                            .when(has_thread, |b| {
                                b.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.model_picker_open = false;
                                    this.mode_menu_open = false;
                                    this.attach_menu_open = false;
                                    this.thread_menu_open = true;
                                    cx.notify();
                                }))
                            }),
                        ),
                )
            })
            .child(
                tool_button("agentNewThread", "add", false, true, window, cx).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.controller.new_thread();
                        this.threads_list_open = false;
                        this.focus_composer_in(window, cx);
                    }),
                ),
            );

        let body = if self.threads_list_open {
            self.render_threads_view(cx)
        } else {
            self.render_timeline(window, cx)
        };
        let ready_timeline = !self.threads_list_open && self.controller.ready();
        let compact_offer = open_thread
            .as_ref()
            .filter(|_| ready_timeline)
            .and_then(|t| self.render_compact_offer(t, window, cx));
        let queued = open_thread
            .as_ref()
            .filter(|_| ready_timeline)
            .and_then(|t| self.render_queued(t, window, cx));
        let meter =
            (!self.threads_list_open && self.controller.ready() && self.controller.cost_meter())
                .then(|| {
                    open_thread
                        .as_ref()
                        .map(|t| self.render_meter(t, window, cx))
                })
                .flatten();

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
                .child(chip_remove_button(window, cx).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.focus_composer_in(window, cx);
                        this.controller.detach(doc_id);
                        cx.notify();
                    },
                ))),
            );
        }
        if hidden_chips > 0 {
            let mut args = FluentArgs::new();
            args.set("count", hidden_chips as i64);
            chips_row = chips_row.child(
                div()
                    .id("agentMoreFiles")
                    .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .child(tr_fmt_cx(cx, "agent-more", &args))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open_attach_menu(cx);
                    })),
            );
        }

        let composer_focused =
            self.panel_focus == AgentPanelFocus::Composer && self.focus_handle.is_focused(window);
        let composer_border = if composer_focused {
            colour_to_rgba(roles.accent())
        } else {
            colour_to_rgba(roles.control())
        };
        let can_attach = !self.controller.attachable().is_empty();
        let running = open_thread.as_ref().is_some_and(|t| t.running);
        let has_text = !self.composer_text.trim().is_empty();
        let stops = running && !has_text;
        let send_enabled = running || has_text;
        let send_filled = !stops && send_enabled;
        let caret = div()
            .w(px(1.0))
            .h(px(AGENT_COMPOSER_LINE_HEIGHT_PX - 4.0))
            .bg(colour_to_rgba(roles.text()));
        let composer_field = if self.composer_text.is_empty() {
            div()
                .flex()
                .items_center()
                .when(composer_focused, |d| d.child(caret))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_cx(cx, "agent-ask-or-type-to-attach")),
                )
        } else {
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .child(SharedString::from(self.composer_text.clone()))
                .when(composer_focused, |d| d.child(caret))
        };
        let (send_ink, send_accent) = if send_filled {
            (roles.on_accent(), roles.on_accent())
        } else if send_enabled {
            (roles.text(), roles.accent())
        } else {
            (roles.disabled(), roles.disabled())
        };
        let send_down = colour_to_rgba(qt_darker(roles.accent(), 1.15));
        let send = div()
            .id(if stops { "agentStop" } else { "agentSend" })
            .flex_none()
            .size(px(ThemeMetrics::CONTROL_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .when(send_filled, |d| {
                d.bg(colour_to_rgba(roles.accent()))
                    .active(move |s| s.bg(send_down))
            })
            .when(stops, |d| {
                d.bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
            })
            .when(send_enabled, |d| d.cursor_pointer())
            .child(tinted_icon(
                if stops { "media-stop" } else { "ai-send" },
                16.0,
                send_ink,
                send_accent,
                window,
                cx,
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if stops {
                    this.controller.stop();
                    cx.notify();
                } else if !this.composer_text.trim().is_empty() {
                    this.send_composer(cx);
                }
            }));

        let mode_ink = if mode == "full" {
            colour_to_rgba(roles.danger())
        } else {
            colour_to_rgba(roles.text())
        };
        let button_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .child(
                tool_button("agentAttach", "attach", false, can_attach, window, cx).when(
                    can_attach,
                    |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_attach_menu(cx);
                        }))
                    },
                ),
            )
            .child(
                chooser_button(
                    "agentModelButton",
                    SharedString::from(self.model_button_label()),
                    colour_to_rgba(roles.text()),
                    window,
                    cx,
                )
                .child(track_bounds(&self.anchors, |a| &a.model))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.open_model_picker(cx);
                })),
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
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_mode_menu(cx);
                })),
            )
            .child(div().flex_1())
            .child(send);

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
            .child(track_bounds(&self.anchors, |a| &a.composer))
            .when(show_chips, |d| d.child(chips_row))
            .child(
                div()
                    .id("agentComposer")
                    .min_h(px(AGENT_COMPOSER_LINE_HEIGHT_PX))
                    .max_h(px(
                        AGENT_COMPOSER_LINE_HEIGHT_PX * AGENT_COMPOSER_MAX_LINES as f32
                    ))
                    .overflow_y_scroll()
                    .cursor_text()
                    .child(composer_field)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.focus_composer_in(window, cx);
                    })),
            )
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
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .text_size(px(13.0))
            .line_height(relative(1.22))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(track_bounds(&self.anchors, |a| &a.panel))
            .child(header)
            .child(body)
            .children(compact_offer)
            .children(queued)
            .children(meter)
            .when(!self.threads_list_open, |d| d.child(composer_box))
            .when(self.attach_menu_open, |d| {
                d.child(self.render_attach_menu(window, cx))
            })
            .when(self.mode_menu_open, |d| {
                d.child(self.render_mode_menu(window, cx))
            })
            .when(self.model_picker_open, |d| {
                d.child(self.render_model_picker(window, cx))
            })
            .when(self.thread_menu_open, |d| {
                d.child(self.render_thread_menu(window, cx))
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
            .children(self.render_answer_menu(window, cx))
            .into_any_element()
    }
}

fn render_ai_off_card(window: &Window, cx: &mut Context<AgentPanelView>) -> impl IntoElement {
    let roles = active_theme(cx).roles;
    let turn_on = primary_button(
        "agentTurnOnAi",
        tr_cx(cx, "agent-turn-on-ai-9c04d45d"),
        true,
        cx,
    )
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
        .text_size(px(13.0))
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
                        .child(qt_icon("ai-assistant", 14.0, true, window, cx))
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
