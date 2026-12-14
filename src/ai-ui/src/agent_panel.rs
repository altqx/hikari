use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels,
    Point, Render, SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px, size,
};
use hikari_ai::agent_controller::{AgentController, AttachedDoc, OpenThreadView, ThreadListItem};
use hikari_ai::model_picker::ModelPickerRow;
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_shell::qt_controls::{icon as qt_icon, primary_button};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, SettingsChanged, SettingsHandle,
    active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use crate::{tr_bundled, tr_cx, tr_fmt_bundled, tr_fmt_cx};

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
    expanded_details: BTreeSet<u64>,
    hovered_citation: Option<usize>,
    source_card_hovered: bool,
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
            expanded_details: BTreeSet::new(),
            hovered_citation: None,
            source_card_hovered: false,
            open_settings_cb: None,
            _i18n_sub,
            _settings_sub,
        }
    }

    pub fn set_open_settings(&mut self, cb: Arc<dyn Fn(&str) + Send + Sync>) {
        self.open_settings_cb = Some(cb);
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
        if self.threads_list_open {
            self.threads_list_open = false;
            self.panel_focus = AgentPanelFocus::Panel;
            cx.notify();
            return true;
        }
        if self.panel_focus == AgentPanelFocus::ScriptReply {
            self.panel_focus = AgentPanelFocus::Composer;
            cx.notify();
            return true;
        }
        if self.model_picker_open || self.mode_menu_open || self.attach_menu_open {
            self.model_picker_open = false;
            self.mode_menu_open = false;
            self.attach_menu_open = false;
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
        self.model_picker_open = true;
        for agent in self.controller.agents() {
            self.controller.load_agent_models(&agent.agent);
        }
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
                    self.controller.set_model(&val);
                    self.model_picker_open = false;
                    cx.notify();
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

    pub fn hover_citation(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if index.is_some() || !self.source_card_hovered {
            self.hovered_citation = index;
            cx.notify();
        }
    }

    pub fn set_source_card_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.source_card_hovered = hovered;
        if !hovered {
            self.hovered_citation = None;
        }
        cx.notify();
    }

    pub fn visible_source_card(&self) -> Option<usize> {
        self.hovered_citation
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
        let title_text = open_thread.as_ref().map_or_else(
            || tr_cx(cx, "agent-new-thread"),
            |t| SharedString::from(t.title.clone()),
        );
        let attached = open_thread
            .as_ref()
            .map(|t| t.attached.clone())
            .unwrap_or_default();
        let (shown_chips, hidden_chips) = visible_file_chips(&attached);

        let header = div()
            .id("agentHeader")
            .h(px(AGENT_HEADER_HEIGHT_PX))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .px(px(8.0))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(div().id("agentTitle").child(title_text))
            .child(
                div()
                    .id("agentNewThread")
                    .cursor_pointer()
                    .px(px(6.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.controller.new_thread();
                            cx.notify();
                        }),
                    )
                    .child("+"),
            );

        let mut timeline = div()
            .id("agentTimeline")
            .flex_1()
            .min_h(px(AGENT_TIMELINE_MIN_HEIGHT_PX))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(panel_padding_px());

        if self.threads_list_open {
            let matches = self.filtered_threads();
            if matches.is_empty() && !self.thread_search.trim().is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", self.thread_search.trim());
                timeline = timeline.child(
                    div().id("agentNoThreadMatches").size_full().child(
                        EmptyStateView::new(tr_fmt_cx(cx, "agent-no-threads-match", &args))
                            .with_icon("ai-assistant"),
                    ),
                );
            } else {
                for (row_idx, t) in matches.into_iter().enumerate() {
                    let tid = t.id.clone();
                    timeline = timeline.child(
                        div()
                            .id(("agentThreadRow", row_idx))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.controller.open(&tid);
                                    this.threads_list_open = false;
                                    cx.notify();
                                }),
                            )
                            .child(SharedString::from(t.title)),
                    );
                }
            }
        } else {
            for (idx, item) in self.items().iter().enumerate() {
                let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
                let body = match kind {
                    "user" | "text" => SharedString::from(
                        item.get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    ),
                    "ask" | "proposal" | "script" => {
                        SharedString::from(format_approval_summary(item))
                    }
                    "change" => item
                        .get("name")
                        .and_then(Value::as_str)
                        .map(|s| SharedString::from(s.to_owned()))
                        .unwrap_or_else(|| tr_cx(cx, "agent-edit")),
                    _ => SharedString::from(kind.to_owned()),
                };
                timeline = timeline.child(
                    div()
                        .id(("agentItem", idx))
                        .p(px(6.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(roles.raised()))
                        .child(body),
                );
            }
        }

        let mut chips_row = div().flex().flex_row_for(dir).flex_wrap().gap(px(4.0));
        for chip in shown_chips {
            let doc_id = chip.id;
            let title = chip.title.clone();
            chips_row = chips_row.child(
                div()
                    .id(("agentChip", doc_id as usize))
                    .h(px(AGENT_CHIP_HEIGHT_PX))
                    .rounded(px(AGENT_CHIP_RADIUS_PX))
                    .px(px(6.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(4.0))
                    .bg(colour_to_rgba(roles.raised()))
                    .child(div().id("fileChipName").child(SharedString::from(title)))
                    .child(
                        div()
                            .id("fileChipRemove")
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.controller.detach(doc_id);
                                    cx.notify();
                                }),
                            )
                            .child("×"),
                    ),
            );
        }
        if hidden_chips > 0 {
            let mut args = FluentArgs::new();
            args.set("count", hidden_chips as i64);
            chips_row = chips_row.child(
                div()
                    .id("agentMoreFiles")
                    .h(px(AGENT_CHIP_HEIGHT_PX))
                    .px(px(6.0))
                    .child(tr_fmt_cx(cx, "agent-more", &args)),
            );
        }

        let model_label = self.model_button_label();
        let composer_border = if self.panel_focus == AgentPanelFocus::Composer {
            colour_to_rgba(roles.accent())
        } else {
            colour_to_rgba(roles.line())
        };

        let composer_box = div()
            .id("agentComposerBox")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(6.0))
            .m(px(6.0))
            .rounded(px(AGENT_COMPOSER_RADIUS_PX))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(composer_border)
            .child(chips_row)
            .child(
                div()
                    .id("agentComposer")
                    .min_h(px(AGENT_COMPOSER_LINE_HEIGHT_PX))
                    .child(SharedString::from(self.composer_text.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("agentModelButton")
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.open_model_picker(cx)),
                            )
                            .child(SharedString::from(model_label)),
                    )
                    .child(
                        div()
                            .id("agentSend")
                            .h(px(AGENT_SEND_HEIGHT_PX))
                            .px(px(8.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.accent()))
                            .text_color(colour_to_rgba(roles.on_accent()))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.send_composer(cx)),
                            )
                            .child(tr_cx(cx, "agent-send")),
                    ),
            );

        div()
            .id("agentView")
            .flex()
            .flex_col()
            .size_full()
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(header)
            .child(timeline)
            .child(composer_box)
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
