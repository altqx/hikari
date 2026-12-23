use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::pin::pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::channel::mpsc;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{
    AnyView, App, AppContext as _, AsyncApp, Bounds, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _, Subscription, Task,
    WeakEntity, Window, div, px,
};
use hikari_ai::features::{
    AcpAgent, AiFeatures, AiMcp, AiMcpServers, AiSettingsStore, McpServerForm, McpServerRow,
};
use hikari_ai::settings_controller::{
    AgentRow, AiSettingsController, ComponentsState, ProviderRow,
};
use hikari_settings::{SettingValue, WindowId, ids as setting_ids};
use hikari_shell::controls::{CheckBox, ControlColours, LinkButton, rgba};
use hikari_shell::{
    I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _, MessageBoxSpec, MessageChoice,
    MessageChoiceRole, MessageHost, NoticeSeverity, SettingsChanged, SettingsHandle,
    SettingsPageId, SettingsPageMeta, SettingsPageRegistration, SettingsPageState,
    SettingsSectionMeta, SettingsTab, panel_padding_px,
};
use url::Url;

use crate::component_section::AiComponentSectionView;
use crate::settings_bridge::flush_ai_settings_outbound;
use crate::{tr_bundled, tr_cx};

mod agent;
mod inline_actions;
mod models;
mod parts;
mod provider_form;
mod providers;
mod setting_rows;
mod skills;
mod web_search;

use agent::CostCaps;
use inline_actions::{ActionEditor, InlineFields};
use models::{RoleButton, RolePicker};
pub(crate) use parts::failure_text;
use parts::{bullet_box, check_note, direction, section, tracked};
use provider_form::ProviderFormView;
use setting_rows::FileSetting;
use skills::SkillsList;
use web_search::SearchKeyEntry;

const SECTION_GAP: f32 = 24.0;
const PROGRESS_POLL: Duration = Duration::from_millis(250);
const KEPT_WHILE_OFF: [&str; 3] = [
    "options-your-providers-and-their-keys",
    "options-your-agent-threads",
    "options-downloaded-ai-component",
];
const HIDDEN_WHILE_OFF: [&str; 4] = [
    "options-inline-ai-actions-and-ai",
    "options-ai-commands-in-command-search",
    "options-ai-in-getting-started-and",
    "options-mcp-server-which-stops-listening",
];

pub const AI_SETTINGS_PAGE_ID: &str = "ai";
pub const AI_SETTINGS_PAGE_ORDER: u16 = 1300;
pub const LOW_RIGHTS_WARNING_TEXT: &str = "On Windows this agent runs with low rights. It can read your files and other apps’ saved passwords, but not HikariSub’s keys.";

pub struct AiSettingsPageRegistration {
    features: AiFeatures,
    controller: AiSettingsController,
    settings: Arc<Mutex<AiSettingsStore>>,
    mcp_servers: Arc<AiMcpServers>,
    mcp: Option<Arc<AiMcp>>,
    skills_folder: Option<PathBuf>,
}

impl AiSettingsPageRegistration {
    pub fn new(
        controller: AiSettingsController,
        features: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        mcp_servers: Arc<AiMcpServers>,
        mcp: Option<Arc<AiMcp>>,
    ) -> Self {
        Self {
            controller,
            features,
            settings,
            mcp_servers,
            mcp,
            skills_folder: None,
        }
    }

    /// The folder with the user's own skills.
    pub fn with_skills_folder(mut self, folder: Option<PathBuf>) -> Self {
        self.skills_folder = folder;
        self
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
                    setting_ids: vec![Cow::Borrowed(setting_ids::AI_OFF)],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-providers"),
                    title_ftl: Cow::Borrowed("options-providers"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: Vec::new(),
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-models"),
                    title_ftl: Cow::Borrowed("options-models"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::TRANSLATION_TRANSLATOR),
                        Cow::Borrowed(setting_ids::TRANSLATION_REVIEWER),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-web-search"),
                    title_ftl: Cow::Borrowed("options-web-search"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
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
                    setting_ids: vec![Cow::Borrowed(setting_ids::AI_AGENTS_CUSTOM)],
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
                    id: Cow::Borrowed("ai-agent"),
                    title_ftl: Cow::Borrowed("options-agent"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_AGENT_MODE),
                        Cow::Borrowed(setting_ids::AI_AGENT_THREAD_CAP_CENTS),
                        Cow::Borrowed(setting_ids::AI_AGENT_DAILY_CAP_CENTS),
                        Cow::Borrowed(setting_ids::AI_AGENT_COST_METER),
                        Cow::Borrowed(setting_ids::AI_AGENT_AUTO_COMPACT),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-skills"),
                    title_ftl: Cow::Borrowed("options-skills"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: Vec::new(),
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-inline"),
                    title_ftl: Cow::Borrowed("options-inline-actions"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_INLINE_ACTIONS),
                        Cow::Borrowed(setting_ids::AI_INLINE_TRANSLATE_TO),
                        Cow::Borrowed(setting_ids::AI_INLINE_CONTEXT_LINES),
                    ],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-components"),
                    title_ftl: Cow::Borrowed("options-ai-components"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![Cow::Borrowed(setting_ids::AI_AUTO_UPDATE)],
                },
                SettingsSectionMeta {
                    id: Cow::Borrowed("ai-privacy"),
                    title_ftl: Cow::Borrowed("options-privacy"),
                    literal_title: None,
                    keywords_ftl: None,
                    project: false,
                    setting_ids: vec![
                        Cow::Borrowed(setting_ids::AI_PROMPT_CACHING),
                        Cow::Borrowed(setting_ids::AI_EXCLUDE),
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
        let controller = self.controller.clone();
        open_urls_from(&controller, cx);
        let settings = Arc::clone(&self.settings);
        let mcp_servers = Arc::clone(&self.mcp_servers);
        let mcp = self.mcp.clone();
        let features = self.features.clone();
        let skills_folder = self.skills_folder.clone();
        cx.new(|cx| {
            let mut page = AiSettingsPageView::new(
                state,
                features,
                settings,
                controller,
                mcp_servers,
                mcp,
                cx,
            );
            page.set_skills_folder(skills_folder, cx);
            page
        })
        .into()
    }
}

fn open_urls_from(controller: &AiSettingsController, cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded::<Url>();
    controller.set_open_url(Arc::new(move |url| {
        let _ = tx.unbounded_send(url.clone());
    }));
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(url) = rx.next().await {
            cx.update(|cx| cx.open_url(url.as_str()));
        }
    })
    .detach();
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
    provider_form: Option<OpenProviderForm>,
    add_button: Rc<Cell<Bounds<Pixels>>>,
    page_bounds: Rc<Cell<Bounds<Pixels>>>,
    role_buttons: Vec<RoleButton>,
    role_picker: Option<RolePicker>,
    translation_models: Option<[FileSetting; 2]>,
    search_key: Option<SearchKeyEntry>,
    cost_caps: Option<CostCaps>,
    skills: SkillsList,
    action_editor: Option<ActionEditor>,
    inline_fields: Option<InlineFields>,
    never_sent: Option<FileSetting>,
    components: Entity<AiComponentSectionView>,
    messages: Entity<MessageHost>,
    _changes: Task<()>,
    _subscription: Subscription,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
}

struct OpenProviderForm {
    view: Entity<ProviderFormView>,
    _closed: [Subscription; 2],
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
        let sub = cx.observe(&state, |this, state, cx| {
            let project = state.read(cx).project_root.clone();
            this.set_skills_project(project, cx);
            cx.notify();
        });
        let skills = SkillsList::of_project(state.read(cx).project_root.clone());
        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings_entity| {
                    cx.subscribe(&settings_entity, |this, _, event: &SettingsChanged, cx| {
                        if event.full_reload
                            || event
                                .changed_ids
                                .iter()
                                .any(|id| id.starts_with("ai.") || id.starts_with("translation."))
                        {
                            this.sync_search_service(cx);
                            cx.notify();
                        }
                    })
                });
        let components = cx.new(|cx| AiComponentSectionView::new(features.clone(), cx));
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|handle| handle.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        cx.on_release(|this: &mut Self, _| this.drop_provider_form())
            .detach();
        let mut page = Self {
            state,
            _changes: Self::watch(&controller, cx),
            provider_form: None,
            add_button: Rc::default(),
            page_bounds: Rc::default(),
            role_buttons: RoleButton::all(cx),
            role_picker: None,
            translation_models: None,
            search_key: None,
            cost_caps: None,
            skills,
            action_editor: None,
            inline_fields: None,
            never_sent: None,
            components,
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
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
        };
        page.sync_search_service(cx);
        page.read_skill_folders(cx);
        page
    }

    fn watch(controller: &AiSettingsController, cx: &mut Context<Self>) -> Task<()> {
        let (tx, mut rx) = mpsc::unbounded::<()>();
        controller.on_changed(Arc::new(move || tx.unbounded_send(()).is_ok()));
        let controller = controller.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                let closed = if controller.download().active {
                    let timer = pin!(cx.background_executor().timer(PROGRESS_POLL).fuse());
                    let change = pin!(rx.next().fuse());
                    matches!(select(timer, change).await, Either::Right((None, _)))
                } else {
                    rx.next().await.is_none()
                };
                while rx.try_recv().is_ok() {}
                if closed || this.update(cx, Self::controller_changed).is_err() {
                    break;
                }
            }
        })
    }

    pub fn ai_on(&self) -> bool {
        self.features.on()
    }

    pub fn set_ai_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.put(setting_ids::AI_OFF, !on, cx);
    }

    fn put(&mut self, setting: &str, value: impl Into<SettingValue>, cx: &mut Context<Self>) {
        if let Some(settings_entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings_entity.update(cx, |s, cx| {
                let _ = s.set(setting, value, cx);
            });
        } else {
            let _ = self
                .settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set(setting, value);
            self.features.sync_setting(setting);
        }
        cx.notify();
    }

    fn stored(&self, setting: &str, cx: &App) -> SettingValue {
        match cx.try_global::<SettingsHandle>() {
            Some(settings) => settings.0.read(cx).value(setting, WindowId::YOURS),
            None => {
                let settings = self.settings.lock().unwrap_or_else(|e| e.into_inner());
                settings.value(setting)
            }
        }
    }

    fn ask_first(
        &mut self,
        title: SharedString,
        text: SharedString,
        detail: SharedString,
        yes: SharedString,
        act: impl FnOnce() + 'static,
        cx: &mut Context<Self>,
    ) {
        let cancel = tr_cx(cx, "options-cancel").to_string();
        let spec = MessageBoxSpec {
            title: title.to_string(),
            text: text.to_string(),
            detail: Some(detail.to_string()),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "yes",
                    yes.to_string(),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new("cancel", cancel, MessageChoiceRole::Reject, true),
            ],
            ..MessageBoxSpec::default()
        };
        self.messages.update(cx, |messages, cx| {
            messages.ask(
                spec,
                Some(Box::new(move |outcome, _, _| {
                    if outcome.choice_id == "yes" {
                        act();
                    }
                })),
                cx,
            );
        });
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

impl AiSettingsPageView {
    fn ai_features_section(&self, on: bool, cx: &mut Context<Self>) -> gpui::Div {
        let this = cx.entity().downgrade();
        let turn_off = CheckBox::new(
            "setting_ai.off",
            tr_cx(cx, "options-turn-off-all-ai-features"),
        )
        .inset(1.0, 9.0)
        .wrap()
        .bold()
        .checked(!on)
        .on_toggle(move |off, _, cx| {
            let _ = this.update(cx, |this, cx| this.set_ai_on(!off, cx));
        });
        section(
            tr_cx(cx, "options-ai-features"),
            false,
            None,
            div().child(turn_off).child(check_note(
                tr_cx(cx, "options-nothing-ai-related-downloads-starts"),
                cx,
            )),
            cx,
        )
    }

    fn components_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let components = self.components.clone();
        let whats_new = LinkButton::new("aiWhatsNew", tr_cx(cx, "options-what-s-new"))
            .icon("open-link")
            .on_click(move |_, window, cx| {
                components.update(cx, |view, cx| view.open_whats_new(window, cx));
            })
            .into_any_element();
        section(
            tr_cx(cx, "options-ai-components"),
            true,
            Some(whats_new),
            div().child(self.components.clone()),
            cx,
        )
    }

    fn agents_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let warning = rgba(ControlColours::active(cx).warning);
        let rows = self.agents().into_iter().enumerate().map(|(idx, agent)| {
            let warn = self.low_rights_warning_for(&agent).map(|text| {
                div()
                    .id(("aiAgentLowRights", idx))
                    .text_color(warning)
                    .child(SharedString::from(text))
            });
            div()
                .id(("aiAgent", idx))
                .child(SharedString::from(agent.id))
                .children(warn)
        });
        section(
            tr_cx(cx, "options-external-agents"),
            true,
            None,
            div().children(rows),
            cx,
        )
    }

    fn mcp_section(&self, cx: &mut Context<Self>) -> gpui::Div {
        let danger = rgba(ControlColours::active(cx).danger);
        let servers = self.mcp_servers();
        let mut rows = div();
        if servers.is_empty() && !self.mcp_form_open {
            rows = rows.child(tr_cx(cx, "options-no-mcp-servers-yet-add"));
        }
        rows = rows.children(servers.into_iter().enumerate().map(|(idx, server)| {
            div()
                .id(("aiMcpServer", idx))
                .child(SharedString::from(server.name))
        }));
        if self.mcp_form_open && !self.mcp_form_error.is_empty() {
            rows = rows.child(
                div()
                    .id("aiMcpServerError")
                    .text_color(danger)
                    .child(SharedString::from(self.mcp_form_error.clone())),
            );
        }
        section(tr_cx(cx, "options-mcp-servers"), true, None, rows, cx)
    }

    fn project_page(&self, state: &SettingsPageState, cx: &Context<Self>) -> gpui::Div {
        let folder = state.project_root.as_ref().map_or_else(
            || tr_cx(cx, "options-this-window-has-no-project"),
            |root| SharedString::from(root.display().to_string()),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(panel_padding_px())
            .child(tr_cx(cx, "options-ai"))
            .child(folder)
    }
}

impl Render for AiSettingsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = rgba(ControlColours::active(cx).text);
        let page = div()
            .id("settingsAiPage")
            .flex()
            .flex_col()
            .w_full()
            .gap(px(SECTION_GAP))
            .text_color(text)
            .text_align_for(direction(cx));
        let state = self.state.read(cx).clone();
        if state.tab == SettingsTab::Project {
            return page.child(self.project_page(&state, cx));
        }
        let on = self.ai_on();
        let question = self.messages.read(cx).box_view().clone();
        let page = page
            .child(div().absolute().child(question))
            .child(self.ai_features_section(on, cx));
        if !on {
            return page.child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(12.0))
                    .child(bullet_box(
                        "options-kept-while-ai-is-off",
                        &KEPT_WHILE_OFF,
                        cx,
                    ))
                    .child(bullet_box(
                        "options-hidden-while-ai-is-off",
                        &HIDDEN_WHILE_OFF,
                        cx,
                    )),
            );
        }
        let providers = self.providers_section(cx);
        let models = self.models_section(window, cx);
        let web_search = self.web_search_section(window, cx);
        let agent = self.agent_section(window, cx);
        let inline = self.inline_section(window, cx);
        let privacy = self.privacy_section(window, cx);
        let page = page
            .child(tracked(&self.page_bounds, div()).absolute().size_full())
            .children(self.role_picker_view())
            .child(providers)
            .child(models)
            .child(web_search)
            .child(self.agents_section(cx))
            .child(self.mcp_section(cx))
            .child(agent)
            .child(self.skills_section(window, cx))
            .child(inline);
        let page = if self.components.read(cx).present(cx) {
            page.child(self.components_section(cx))
        } else {
            page
        };
        page.child(privacy)
    }
}
