use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px,
};
use hikari_ai::features::{
    AcpAgent, AiFeatures, AiMcp, AiMcpServers, AiSettingsStore, McpServerForm, McpServerRow,
};
use hikari_ai::settings_controller::{
    AgentRow, AiSettingsController, ComponentsState, ProviderForm, ProviderRow,
};
use hikari_settings::ids as setting_ids;
use hikari_shell::{
    I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, SettingsChanged,
    SettingsHandle, SettingsPageId, SettingsPageMeta, SettingsPageRegistration, SettingsPageState,
    SettingsSectionMeta, SettingsTab, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::ThemeMetrics;

use crate::settings_bridge::flush_ai_settings_outbound;
use crate::{tr_bundled, tr_cx};

pub const AI_SETTINGS_PAGE_ID: &str = "ai";
pub const AI_SETTINGS_PAGE_ORDER: u16 = 1300;
pub const LOW_RIGHTS_WARNING_TEXT: &str = "On Windows this agent runs with low rights. It can read your files and other apps’ saved passwords, but not HikariSub’s keys.";

pub struct AiSettingsPageRegistration {
    features: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    mcp_servers: Arc<AiMcpServers>,
    mcp: Option<Arc<AiMcp>>,
}

impl AiSettingsPageRegistration {
    pub fn new(
        features: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        mcp_servers: Arc<AiMcpServers>,
        mcp: Option<Arc<AiMcp>>,
    ) -> Self {
        Self {
            features,
            settings,
            mcp_servers,
            mcp,
        }
    }
}

impl SettingsPageRegistration for AiSettingsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(AI_SETTINGS_PAGE_ID),
            title_ftl: Cow::Borrowed("options-ai"),
            icon: Some(Cow::Borrowed("ai-assistant")),
            order: AI_SETTINGS_PAGE_ORDER,
            supports_project_tab: true,
            sections: vec![
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-general"),
                    title_ftl: Cow::Borrowed("options-ai-features"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_OFF),
                        Cow::Borrowed(setting_ids::AI_AUTO_UPDATE),
                        Cow::Borrowed(setting_ids::AI_PROMPT_CACHING),
                        Cow::Borrowed(setting_ids::AI_WEB_SEARCH),
                        Cow::Borrowed(setting_ids::AI_SEARCH_SERVICE),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-agents"),
                    title_ftl: Cow::Borrowed("options-external-agents"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_AGENT_MODE),
                        Cow::Borrowed(setting_ids::AI_AGENT_THREAD_CAP_CENTS),
                        Cow::Borrowed(setting_ids::AI_AGENT_DAILY_CAP_CENTS),
                        Cow::Borrowed(setting_ids::AI_AGENT_COST_METER),
                        Cow::Borrowed(setting_ids::AI_AGENT_AUTO_COMPACT),
                        Cow::Borrowed(setting_ids::AI_AGENTS_CUSTOM),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-mcp"),
                    title_ftl: Cow::Borrowed("options-mcp-servers"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_MCP_SERVER),
                        Cow::Borrowed(setting_ids::AI_MCP_HTTP),
                        Cow::Borrowed(setting_ids::AI_MCP_SKILLS),
                        Cow::Borrowed(setting_ids::AI_MCP_SERVERS),
                        Cow::Borrowed(setting_ids::AI_MCP_PLUGIN_SERVERS),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-project"),
                    title_ftl: Cow::Borrowed("options-project"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: true,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_EXCLUDE),
                        Cow::Borrowed(setting_ids::TRANSLATION_TRANSLATOR),
                        Cow::Borrowed(setting_ids::TRANSLATION_REVIEWER),
                        Cow::Borrowed(setting_ids::TRANSLATION_SOURCE_LANGUAGE),
                        Cow::Borrowed(setting_ids::TRANSLATION_TARGET_LANGUAGE),
                    ],
                },
            ],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        let controller = AiSettingsController::new(self.features.clone());
        let settings = Arc::clone(&self.settings);
        let mcp_servers = Arc::clone(&self.mcp_servers);
        let mcp = self.mcp.clone();
        let features = self.features.clone();
        cx.new(|cx| {
            AiSettingsPageView::new(state, features, settings, controller, mcp_servers, mcp, cx)
        })
        .into()
    }
}

pub struct AiSettingsPageView {
    state: Entity<SettingsPageState>,
    features: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    controller: AiSettingsController,
    mcp_servers: Arc<AiMcpServers>,
    mcp: Option<Arc<AiMcp>>,
    low_rights: bool,
    mcp_form_open: bool,
    mcp_form_error: String,
    _subscription: Subscription,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
}

impl AiSettingsPageView {
    pub fn new(
        state: Entity<SettingsPageState>,
        features: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        controller: AiSettingsController,
        mcp_servers: Arc<AiMcpServers>,
        mcp: Option<Arc<AiMcp>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.observe(&state, |_this, _state, cx| {
            cx.notify();
        });
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings_entity| {
                    cx.subscribe(&settings_entity, |_, _, event: &SettingsChanged, cx| {
                        if event.full_reload
                            || event.changed_ids.iter().any(|id| id.starts_with("ai."))
                        {
                            cx.notify();
                        }
                    })
                });
        Self {
            state,
            features,
            settings,
            controller,
            mcp_servers,
            mcp,
            low_rights: cfg!(windows),
            mcp_form_open: false,
            mcp_form_error: String::new(),
            _subscription: sub,
            _i18n_sub,
            _settings_sub,
        }
    }

    pub fn ai_on(&self) -> bool {
        self.features.on()
    }

    pub fn set_ai_on(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(settings_entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings_entity.update(cx, |s, cx| {
                let _ = s.set(setting_ids::AI_OFF, !on, cx);
            });
        } else {
            let _ = self
                .settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set(setting_ids::AI_OFF, !on);
            self.features.sync_setting(setting_ids::AI_OFF);
        }
        cx.notify();
    }

    pub fn controller(&self) -> &AiSettingsController {
        &self.controller
    }

    pub fn providers(&self) -> Vec<ProviderRow> {
        if !self.ai_on() {
            return Vec::new();
        }
        self.controller.providers()
    }

    pub fn save_provider(
        &mut self,
        form: &ProviderForm,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let res = self
            .controller
            .save_draft(form)
            .map_err(|draft| draft.error);
        cx.notify();
        res
    }

    pub fn agents(&self) -> Vec<AgentRow> {
        if !self.ai_on() {
            return Vec::new();
        }
        self.controller.agents()
    }

    pub fn set_low_rights(&mut self, low_rights: bool, cx: &mut Context<Self>) {
        self.low_rights = low_rights;
        cx.notify();
    }

    pub fn low_rights_warning_for(&self, row: &AgentRow) -> Option<String> {
        if self.low_rights && row.found && row.refused.is_empty() {
            Some(tr_bundled("options-on-windows-this-agent-runs"))
        } else {
            None
        }
    }

    pub fn acp_agents(&self) -> Vec<AcpAgent> {
        if !self.ai_on() {
            return Vec::new();
        }
        self.features.acp_agents()
    }

    pub fn set_custom_acp_agents(&mut self, agents: &[AcpAgent], cx: &mut Context<Self>) {
        self.features.set_custom_agents(agents);
        flush_ai_settings_outbound(cx);
        cx.notify();
    }

    pub fn mcp_servers(&self) -> Vec<McpServerRow> {
        if !self.ai_on() {
            return Vec::new();
        }
        self.mcp_servers.servers()
    }

    pub fn open_mcp_server_form(&mut self, cx: &mut Context<Self>) {
        self.mcp_form_open = true;
        self.mcp_form_error.clear();
        cx.notify();
    }

    pub fn mcp_form_open(&self) -> bool {
        self.mcp_form_open
    }

    pub fn mcp_form_error(&self) -> &str {
        &self.mcp_form_error
    }

    pub fn save_mcp_server(
        &mut self,
        form: McpServerForm,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        match self.mcp_servers.save(form) {
            Ok(id) => {
                self.mcp_form_open = false;
                self.mcp_form_error.clear();
                flush_ai_settings_outbound(cx);
                cx.notify();
                Ok(id)
            }
            Err(err) => {
                self.mcp_form_error = err.to_owned();
                cx.notify();
                Err(err)
            }
        }
    }

    pub fn remove_mcp_server(&mut self, id: &str, cx: &mut Context<Self>) {
        self.mcp_servers.remove(id);
        flush_ai_settings_outbound(cx);
        cx.notify();
    }

    pub fn mcp_offers_component(&self) -> bool {
        self.ai_on() && self.controller.component_needed()
    }

    pub fn components(&self) -> ComponentsState {
        self.controller.components()
    }

    pub fn update_components(&mut self, cx: &mut Context<Self>) -> Result<Option<String>, String> {
        let res = self.controller.update_components();
        cx.notify();
        res
    }

    pub fn update_agent(&mut self, agent: &str, cx: &mut Context<Self>) {
        self.controller.update_agent(agent);
        cx.notify();
    }

    pub fn mcp(&self) -> Option<&Arc<AiMcp>> {
        self.mcp.as_ref()
    }
}

impl Render for AiSettingsPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let page_state = self.state.read(cx).clone();
        let theme = active_theme(cx);
        let roles = theme.roles;
        let on = self.ai_on();

        let mut root = div()
            .id("settingsAiPage")
            .flex()
            .flex_col()
            .w_full()
            .overflow_y_scroll()
            .gap(px(10.0))
            .p(panel_padding_px())
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir);

        if page_state.tab == SettingsTab::Project {
            let folder_label = page_state.project_root.as_ref().map_or_else(
                || tr_cx(cx, "options-this-window-has-no-project"),
                |p| SharedString::from(p.display().to_string()),
            );
            return root
                .child(
                    div()
                        .id("settingsAiProjectHeader")
                        .child(tr_cx(cx, "options-ai")),
                )
                .child(div().id("settingsAiProjectFolder").child(folder_label));
        }

        root = root.child(
            div()
                .id("aiEnableToggle")
                .flex()
                .flex_row_for(dir)
                .justify_between()
                .items_center()
                .p(px(8.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.raised()))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        let next = !this.ai_on();
                        this.set_ai_on(next, cx);
                    }),
                )
                .child(tr_cx(cx, "options-ai-features"))
                .child(tr_cx(cx, if on { "options-on" } else { "options-off" })),
        );

        if !on {
            return root;
        }

        let providers = self.providers();
        let mut providers_box = div()
            .id("aiProvidersSection")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(tr_cx(cx, "options-providers"));
        for (idx, p) in providers.iter().enumerate() {
            providers_box = providers_box.child(
                div()
                    .id(("aiProvider", idx))
                    .child(SharedString::from(p.name.clone())),
            );
        }
        root = root.child(providers_box);

        let agents = self.agents();
        let mut agents_box = div()
            .id("aiAgentsSection")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(tr_cx(cx, "options-external-agents"));
        for (idx, a) in agents.iter().enumerate() {
            let mut row = div()
                .id(("aiAgent", idx))
                .flex()
                .flex_col()
                .child(SharedString::from(a.id.clone()));
            if let Some(warn) = self.low_rights_warning_for(a) {
                row = row.child(
                    div()
                        .id(("aiAgentLowRights", idx))
                        .text_color(colour_to_rgba(roles.warning()))
                        .child(SharedString::from(warn)),
                );
            }
            agents_box = agents_box.child(row);
        }
        root = root.child(agents_box);

        let mcp_servers = self.mcp_servers();
        let mut mcp_box = div()
            .id("aiMcpServers")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(tr_cx(cx, "options-mcp-servers"));
        if mcp_servers.is_empty() && !self.mcp_form_open {
            mcp_box = mcp_box.child(
                div()
                    .id("aiNoMcpServers")
                    .child(tr_cx(cx, "options-no-mcp-servers-yet-add")),
            );
        }
        for (idx, s) in mcp_servers.iter().enumerate() {
            mcp_box = mcp_box.child(
                div()
                    .id(("aiMcpServer", idx))
                    .child(SharedString::from(s.name.clone())),
            );
        }
        if self.mcp_form_open {
            let mut form = div().id("aiMcpServerForm").flex().flex_col().gap(px(4.0));
            if !self.mcp_form_error.is_empty() {
                form = form.child(
                    div()
                        .id("aiMcpServerError")
                        .text_color(colour_to_rgba(roles.danger()))
                        .child(SharedString::from(self.mcp_form_error.clone())),
                );
            }
            mcp_box = mcp_box.child(form);
        }
        root = root.child(mcp_box);

        root
    }
}
