use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Wire {
    ChatCompletions,
    Responses,
    AnthropicMessages,
    Gemini,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    OpenRouter,
    OpenAI,
    Anthropic,
    Gemini,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Chat,
    Translator,
    Reviewer,
    Vision,
    Judge,
}

pub const ROLES: [Role; 5] = [
    Role::Chat,
    Role::Translator,
    Role::Reviewer,
    Role::Vision,
    Role::Judge,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SearchService {
    Brave,
    Tavily,
    Exa,
    Firecrawl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopReason {
    End,
    ToolUse,
    MaxTokens,
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    NoProvider,
    NoModel,
    Key,
    InsecureKey,
    Network,
    Timeout,
    Unauthorized,
    RateLimited,
    Rejected,
    Server,
    Malformed,
    Cancelled,
}

pub const ALL_ERROR_KINDS: [ErrorKind; 12] = [
    ErrorKind::NoProvider,
    ErrorKind::NoModel,
    ErrorKind::Key,
    ErrorKind::InsecureKey,
    ErrorKind::Network,
    ErrorKind::Timeout,
    ErrorKind::Unauthorized,
    ErrorKind::RateLimited,
    ErrorKind::Rejected,
    ErrorKind::Server,
    ErrorKind::Malformed,
    ErrorKind::Cancelled,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyError {
    NotFound,
    Denied,
    Unavailable,
    NotPrivate,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SaveError {
    Config,
    Key,
    KeychainDenied,
    KeychainUnavailable,
    KeychainNotPrivate,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ReasoningEffort {
    Low,
    #[default]
    Medium,
    High,
}

impl ReasoningEffort {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_str_opt(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub tools: bool,
    pub vision: bool,
    pub video: bool,
    pub audio: bool,
    pub reasoning: bool,
    pub fast: bool,
}

/// US dollars per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cached_input: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_hour: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub capabilities: Option<Capabilities>,
    pub price: Option<Price>,
    pub context_tokens: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub preset: Preset,
    pub wire: Wire,
    pub base_url: String,
    pub needs_key: bool,
    pub signed_in: bool,
    pub defaults: Capabilities,
    pub models: Vec<Model>,
    pub capability_overrides: BTreeMap<String, Capabilities>,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            preset: Preset::Custom,
            wire: Wire::ChatCompletions,
            base_url: String::new(),
            needs_key: true,
            signed_in: false,
            defaults: Capabilities::default(),
            models: Vec::new(),
            capability_overrides: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
}

impl ModelRef {
    pub fn new(provider_id: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub providers: Vec<Provider>,
    pub roles: BTreeMap<Role, ModelRef>,
}

impl Config {
    pub fn enabled(&self) -> bool {
        !self.providers.is_empty()
    }

    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }

    pub fn model_for(&self, role: Role) -> Option<&ModelRef> {
        for candidate in [role, Role::Chat] {
            if let Some(model) = self.roles.get(&candidate)
                && self.provider(&model.provider_id).is_some()
            {
                return Some(model);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cached_input_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_write_hour_tokens: i64,
    pub reported_cost: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments_json: String,
    pub signature: String,
}

pub type StreamId = u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiError {
    pub kind: ErrorKind,
    pub http_status: i32,
    pub detail: String,
}

impl AiError {
    pub fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            http_status: 0,
            detail: String::new(),
        }
    }

    pub fn with_detail(kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            http_status: 0,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CitedSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Citation {
    pub index: i32,
    pub url: String,
    pub title: String,
    pub quote: String,
    pub span: Option<CitedSpan>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub reason: StopReason,
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
    pub citations: Vec<Citation>,
    pub search_suggestions: String,
    pub provider_state: String,
}

impl Default for Finished {
    fn default() -> Self {
        Self {
            reason: StopReason::End,
            text: String::new(),
            tool_calls: Vec::new(),
            usage: Usage::default(),
            citations: Vec::new(),
            search_suggestions: String::new(),
            provider_state: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    TextDelta(String),
    ToolCallStarted {
        index: i32,
        id: String,
        name: String,
    },
    ToolCallArguments {
        index: i32,
        delta: String,
    },
    Finished(Finished),
    Failed(AiError),
}

/// Persistent store for AI provider configuration.
pub trait ConfigStore {
    fn load(&self) -> Config;
    fn save(&mut self, config: &Config) -> bool;
}

/// Secret store for provider and search API keys.
pub trait KeyStore {
    fn read(&mut self, id: &str) -> Result<String, KeyError>;
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError>;
    fn remove(&mut self, id: &str) -> Result<(), KeyError>;
}

pub fn wire_id(wire: Wire) -> &'static str {
    match wire {
        Wire::ChatCompletions => "chat-completions",
        Wire::Responses => "responses",
        Wire::AnthropicMessages => "anthropic-messages",
        Wire::Gemini => "gemini",
    }
}

pub fn wire_from_id(id: &str) -> Option<Wire> {
    match id {
        "chat-completions" => Some(Wire::ChatCompletions),
        "responses" => Some(Wire::Responses),
        "anthropic-messages" => Some(Wire::AnthropicMessages),
        "gemini" => Some(Wire::Gemini),
        _ => None,
    }
}

pub fn preset_id(preset: Preset) -> &'static str {
    match preset {
        Preset::OpenRouter => "openrouter",
        Preset::OpenAI => "openai",
        Preset::Anthropic => "anthropic",
        Preset::Gemini => "gemini",
        Preset::Custom => "custom",
    }
}

pub fn preset_from_id(id: &str) -> Option<Preset> {
    match id {
        "openrouter" => Some(Preset::OpenRouter),
        "openai" => Some(Preset::OpenAI),
        "anthropic" => Some(Preset::Anthropic),
        "gemini" => Some(Preset::Gemini),
        "custom" => Some(Preset::Custom),
        _ => None,
    }
}

pub fn role_id(role: Role) -> &'static str {
    match role {
        Role::Chat => "chat",
        Role::Translator => "translator",
        Role::Reviewer => "reviewer",
        Role::Vision => "vision",
        Role::Judge => "judge",
    }
}

pub fn role_from_id(id: &str) -> Option<Role> {
    match id {
        "chat" => Some(Role::Chat),
        "translator" => Some(Role::Translator),
        "reviewer" => Some(Role::Reviewer),
        "vision" => Some(Role::Vision),
        "judge" => Some(Role::Judge),
        _ => None,
    }
}

pub fn search_service_id(service: SearchService) -> &'static str {
    match service {
        SearchService::Brave => "brave",
        SearchService::Tavily => "tavily",
        SearchService::Exa => "exa",
        SearchService::Firecrawl => "firecrawl",
    }
}

pub fn search_service_from_id(id: &str) -> Option<SearchService> {
    match id {
        "brave" => Some(SearchService::Brave),
        "tavily" => Some(SearchService::Tavily),
        "exa" => Some(SearchService::Exa),
        "firecrawl" => Some(SearchService::Firecrawl),
        _ => None,
    }
}

pub fn search_key_entry(service: SearchService) -> String {
    format!("search:{}", search_service_id(service))
}

pub fn searches_natively(provider: &Provider) -> bool {
    match provider.preset {
        Preset::Anthropic => provider.wire == Wire::AnthropicMessages,
        Preset::OpenAI => provider.wire == Wire::Responses,
        Preset::Gemini => provider.wire == Wire::Gemini,
        Preset::OpenRouter => provider.wire == Wire::ChatCompletions,
        Preset::Custom => false,
    }
}

pub fn stop_reason_from_id(id: &str) -> Option<StopReason> {
    match id {
        "end" => Some(StopReason::End),
        "toolUse" => Some(StopReason::ToolUse),
        "maxTokens" => Some(StopReason::MaxTokens),
        "refused" => Some(StopReason::Refused),
        _ => None,
    }
}

pub fn error_kind_id(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NoProvider => "noProvider",
        ErrorKind::NoModel => "noModel",
        ErrorKind::Key => "key",
        ErrorKind::InsecureKey => "insecureKey",
        ErrorKind::Network => "network",
        ErrorKind::Timeout => "timeout",
        ErrorKind::Unauthorized => "unauthorized",
        ErrorKind::RateLimited => "rateLimited",
        ErrorKind::Rejected => "rejected",
        ErrorKind::Server => "server",
        ErrorKind::Malformed => "malformed",
        ErrorKind::Cancelled => "cancelled",
    }
}

pub fn error_kind_from_id(id: &str) -> Option<ErrorKind> {
    match id {
        "noProvider" => Some(ErrorKind::NoProvider),
        "noModel" => Some(ErrorKind::NoModel),
        "key" => Some(ErrorKind::Key),
        "insecureKey" => Some(ErrorKind::InsecureKey),
        "network" => Some(ErrorKind::Network),
        "timeout" => Some(ErrorKind::Timeout),
        "unauthorized" => Some(ErrorKind::Unauthorized),
        "rateLimited" => Some(ErrorKind::RateLimited),
        "rejected" => Some(ErrorKind::Rejected),
        "server" => Some(ErrorKind::Server),
        "malformed" => Some(ErrorKind::Malformed),
        "cancelled" => Some(ErrorKind::Cancelled),
        _ => None,
    }
}

pub fn preset_provider(preset: Preset, id: impl Into<String>, name: impl Into<String>) -> Provider {
    let mut provider = Provider {
        id: id.into(),
        name: name.into(),
        preset,
        ..Provider::default()
    };
    match preset {
        Preset::OpenRouter => {
            provider.wire = Wire::ChatCompletions;
            provider.base_url = "https://openrouter.ai/api/v1".to_owned();
            provider.defaults = Capabilities::default();
        }
        Preset::OpenAI => {
            provider.wire = Wire::Responses;
            provider.base_url = "https://api.openai.com/v1".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                ..Capabilities::default()
            };
        }
        Preset::Anthropic => {
            provider.wire = Wire::AnthropicMessages;
            provider.base_url = "https://api.anthropic.com/v1".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                ..Capabilities::default()
            };
        }
        Preset::Gemini => {
            provider.wire = Wire::Gemini;
            provider.base_url = "https://generativelanguage.googleapis.com/v1beta".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                video: true,
                audio: true,
                ..Capabilities::default()
            };
        }
        Preset::Custom => {
            provider.wire = Wire::ChatCompletions;
            provider.needs_key = false;
        }
    }
    provider
}

pub fn capabilities_of(provider: &Provider, model_id: &str) -> Capabilities {
    if let Some(cap) = provider.capability_overrides.get(model_id) {
        return *cap;
    }
    if let Some(model) = provider.models.iter().find(|m| m.id == model_id)
        && let Some(cap) = model.capabilities
    {
        return cap;
    }
    provider.defaults
}

pub fn infer_capabilities_for_model(model_id: &str, base: Capabilities) -> Capabilities {
    let lower = model_id.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(['-', '_', '/', '.', ':'])
        .filter(|t| !t.is_empty())
        .collect();
    let has_token = |needle: &str| tokens.contains(&needle);
    let is_gemini_mm = lower.contains("gemini-4")
        || lower.contains("gemini-3")
        || lower.contains("gemini-2")
        || lower.contains("gemini-1.5");
    let is_openai_astra = lower.contains("gpt-6.3-astra")
        || lower.contains("gpt-6-astra")
        || (lower.contains("gpt-6") && has_token("astra"));
    let is_vision_family = is_gemini_mm
        || is_openai_astra
        || lower.contains("claude-3")
        || lower.contains("claude-4")
        || lower.contains("claude-sonnet")
        || lower.contains("claude-opus")
        || lower.contains("claude-haiku")
        || lower.contains("gpt-4o")
        || lower.contains("gpt-4.1")
        || lower.contains("gpt-5")
        || lower.contains("gpt-6")
        || has_token("vision")
        || has_token("vl");
    let is_audio_family = is_gemini_mm
        || is_openai_astra
        || has_token("audio")
        || lower.contains("gpt-4o-audio")
        || lower.contains("gpt-audio");
    let is_fast_family = has_token("flash")
        || has_token("haiku")
        || has_token("mini")
        || has_token("nano")
        || has_token("fast")
        || has_token("lite");
    let is_reasoning_family = has_token("o1")
        || has_token("o3")
        || has_token("o4")
        || has_token("r1")
        || has_token("reasoner")
        || has_token("reasoning")
        || has_token("thinking")
        || lower.contains("gpt-5")
        || lower.contains("gpt-6")
        || is_openai_astra
        || has_token("opus")
        || lower.contains("sonnet-4")
        || lower.contains("sonnet-3-7")
        || lower.contains("3.7-sonnet")
        || lower.contains("gemini-2.5")
        || lower.contains("gemini-3")
        || lower.contains("gemini-4");
    Capabilities {
        tools: base.tools,
        vision: base.vision || is_vision_family,
        video: base.video || is_gemini_mm || is_openai_astra,
        audio: base.audio || base.video || is_audio_family,
        reasoning: base.reasoning || is_reasoning_family,
        fast: base.fast || is_fast_family,
    }
}

pub fn effective_capabilities_of(provider: &Provider, model_id: &str) -> Capabilities {
    if let Some(cap) = provider.capability_overrides.get(model_id) {
        return *cap;
    }
    let base = capabilities_of(provider, model_id);
    infer_capabilities_for_model(model_id, base)
}

pub fn supports_reasoning_effort(model_ref: &ModelRef, caps: Capabilities) -> bool {
    if caps.reasoning {
        return true;
    }
    if let Some(agent) = external_agent_of(model_ref) {
        return matches!(agent, "claude" | "codex")
            || infer_capabilities_for_model(&model_ref.model_id, Capabilities::default())
                .reasoning;
    }
    infer_capabilities_for_model(&model_ref.model_id, caps).reasoning
}

pub fn cost_of(usage: &Usage, price: Option<&Price>) -> Option<f64> {
    if let Some(reported) = usage.reported_cost {
        return Some(reported);
    }
    let price = price?;
    let hour_writes = usage.cache_write_hour_tokens as f64;
    let minute_writes = (usage.cache_write_tokens - usage.cache_write_hour_tokens) as f64;
    let uncached =
        (usage.input_tokens - usage.cached_input_tokens - usage.cache_write_tokens) as f64;
    let write = price.cache_write.unwrap_or(price.input);
    let cached = price.cached_input.unwrap_or(price.input);
    let hour_write = price.cache_write_hour.unwrap_or(write);
    Some(
        (uncached * price.input
            + (usage.cached_input_tokens as f64) * cached
            + minute_writes * write
            + hour_writes * hour_write
            + (usage.output_tokens as f64) * price.output)
            / 1_000_000.0,
    )
}

pub const DEFAULT_CONTEXT_TOKENS: i64 = 128_000;
pub const AGENT_PROVIDER_PREFIX: &str = "agent:";

pub fn price_of(config: Option<&Config>, model: &ModelRef) -> Option<Price> {
    let provider = config?.provider(&model.provider_id)?;
    provider
        .models
        .iter()
        .find(|m| m.id == model.model_id)
        .and_then(|m| m.price)
}

pub fn context_window_of(config: Option<&Config>, model: &ModelRef) -> i64 {
    if let Some(provider) = config.and_then(|c| c.provider(&model.provider_id))
        && let Some(found) = provider.models.iter().find(|m| m.id == model.model_id)
        && let Some(tokens) = found.context_tokens
        && tokens > 0
    {
        return tokens;
    }
    DEFAULT_CONTEXT_TOKENS
}

pub fn external_agent_of(model: &ModelRef) -> Option<&str> {
    model
        .provider_id
        .strip_prefix(AGENT_PROVIDER_PREFIX)
        .filter(|name| !name.is_empty())
}

pub(crate) fn save_error_of(error: KeyError) -> SaveError {
    match error {
        KeyError::Unavailable => SaveError::KeychainUnavailable,
        KeyError::Denied => SaveError::KeychainDenied,
        KeyError::NotPrivate => SaveError::KeychainNotPrivate,
        KeyError::NotFound | KeyError::Other => SaveError::Key,
    }
}

pub struct Providers<C: ConfigStore, K: KeyStore> {
    configs: C,
    keys: K,
    config: Config,
    key_cache: HashMap<String, String>,
    changed: Option<Box<dyn FnMut() + Send>>,
}

impl<C: ConfigStore, K: KeyStore> Providers<C, K> {
    pub fn new(configs: C, keys: K) -> Self {
        let config = configs.load();
        Self {
            configs,
            keys,
            config,
            key_cache: HashMap::new(),
            changed: None,
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled()
    }

    pub fn configs(&self) -> &C {
        &self.configs
    }

    pub fn configs_mut(&mut self) -> &mut C {
        &mut self.configs
    }

    pub fn keys(&self) -> &K {
        &self.keys
    }

    pub fn keys_mut(&mut self) -> &mut K {
        &mut self.keys
    }

    pub fn observe(&mut self, callback: impl FnMut() + Send + 'static) {
        self.changed = Some(Box::new(callback));
    }

    pub fn add(&mut self, provider: Provider, key: &str) -> Result<(), SaveError> {
        if provider.needs_key && key.is_empty() {
            return Err(SaveError::Key);
        }
        self.store(provider, Some(key))
    }

    pub fn update(&mut self, provider: Provider, key: Option<&str>) -> Result<(), SaveError> {
        if self.config.provider(&provider.id).is_none() {
            return Err(SaveError::Config);
        }
        if let Some(k) = key
            && k.is_empty()
            && provider.needs_key
        {
            return Err(SaveError::Key);
        }
        self.store(provider, key)
    }

    fn store(&mut self, provider: Provider, key: Option<&str>) -> Result<(), SaveError> {
        let new_key = key.filter(|k| !k.is_empty());
        if let Some(secret) = new_key {
            self.keys
                .write(&provider.id, secret)
                .map_err(save_error_of)?;
        }
        let provider_id = provider.id.clone();
        let existed = self.config.provider(&provider_id).is_some();
        let placed = self.place(provider, key);
        if placed.is_err() && new_key.is_some() && !existed {
            let _ = self.keys.remove(&provider_id);
        }
        placed
    }

    /// Saves `provider` in the config; the caller has already written `key` to the key store.
    pub(crate) fn place(&mut self, provider: Provider, key: Option<&str>) -> Result<(), SaveError> {
        let mut next = self.config.clone();
        let provider_id = provider.id.clone();
        let first_model = provider.models.first().map(|m| m.id.clone());
        if let Some(existing) = next.providers.iter_mut().find(|p| p.id == provider_id) {
            *existing = provider;
        } else {
            next.providers.push(provider);
        }
        if !next.roles.contains_key(&Role::Chat)
            && let Some(model_id) = first_model
        {
            next.roles
                .insert(Role::Chat, ModelRef::new(provider_id.clone(), model_id));
        }
        if !self.commit(next) {
            return Err(SaveError::Config);
        }
        match key {
            Some(secret) if !secret.is_empty() => self.remember_key(&provider_id, secret),
            Some(_) => {
                self.key_cache.remove(&provider_id);
            }
            None => {}
        }
        Ok(())
    }

    pub(crate) fn remember_key(&mut self, provider_id: &str, key: &str) {
        if self.config.provider(provider_id).is_some() {
            self.key_cache
                .insert(provider_id.to_owned(), key.to_owned());
        }
    }

    pub(crate) fn has_cached_key(&self, provider_id: &str) -> bool {
        self.key_cache.contains_key(provider_id)
    }

    pub fn remove(&mut self, provider_id: &str) -> Result<(), SaveError> {
        self.forget(provider_id)?;
        match self.keys.remove(provider_id) {
            Ok(()) | Err(KeyError::NotFound) => Ok(()),
            Err(err) => Err(save_error_of(err)),
        }
    }

    /// Drops the provider and its roles; the caller removes its key from the key store.
    pub(crate) fn forget(&mut self, provider_id: &str) -> Result<(), SaveError> {
        let mut next = self.config.clone();
        next.providers.retain(|p| p.id != provider_id);
        next.roles
            .retain(|_, model| model.provider_id != provider_id);
        if !self.commit(next) {
            return Err(SaveError::Config);
        }
        self.key_cache.remove(provider_id);
        Ok(())
    }

    pub fn sign_out(&mut self, provider_id: &str) -> Result<(), SaveError> {
        if self.config.provider(provider_id).is_none() {
            return Ok(());
        }
        match self.keys.remove(provider_id) {
            Ok(()) | Err(KeyError::NotFound) => {}
            Err(err) => return Err(save_error_of(err)),
        }
        self.mark_signed_out(provider_id)
    }

    /// Clears the sign-in mark; the caller has already removed the key from the key store.
    pub(crate) fn mark_signed_out(&mut self, provider_id: &str) -> Result<(), SaveError> {
        self.key_cache.remove(provider_id);
        let mut next = self.config.clone();
        let Some(entry) = next.providers.iter_mut().find(|p| p.id == provider_id) else {
            return Ok(());
        };
        entry.signed_in = false;
        if self.commit(next) {
            Ok(())
        } else {
            Err(SaveError::Config)
        }
    }

    pub fn assign(&mut self, role: Role, model: ModelRef) -> bool {
        if self.config.provider(&model.provider_id).is_none() || model.model_id.is_empty() {
            return false;
        }
        let mut next = self.config.clone();
        next.roles.insert(role, model);
        self.commit(next)
    }

    pub fn unassign(&mut self, role: Role) -> bool {
        let mut next = self.config.clone();
        if next.roles.remove(&role).is_none() {
            return true;
        }
        self.commit(next)
    }

    pub fn set_capabilities(
        &mut self,
        provider_id: &str,
        model_id: &str,
        capabilities: Capabilities,
    ) -> bool {
        let mut next = self.config.clone();
        let Some(provider) = next.providers.iter_mut().find(|p| p.id == provider_id) else {
            return false;
        };
        provider
            .capability_overrides
            .insert(model_id.to_owned(), capabilities);
        self.commit(next)
    }

    pub fn set_models(&mut self, provider_id: &str, models: Vec<Model>) -> bool {
        let mut next = self.config.clone();
        let Some(provider) = next.providers.iter_mut().find(|p| p.id == provider_id) else {
            return false;
        };
        let first_model = models.first().map(|m| m.id.clone());
        provider.models = models;
        if !next.roles.contains_key(&Role::Chat)
            && let Some(model_id) = first_model
        {
            next.roles
                .insert(Role::Chat, ModelRef::new(provider_id, model_id));
        }
        self.commit(next)
    }

    pub fn read_key(&mut self, provider_id: &str) -> Option<String> {
        let provider = self.config.provider(provider_id)?;
        if !provider.needs_key {
            return Some(String::new());
        }
        if let Some(cached) = self.key_cache.get(provider_id) {
            return Some(cached.clone());
        }
        let key = self.keys.read(provider_id).ok()?;
        self.key_cache.insert(provider_id.to_owned(), key.clone());
        Some(key)
    }

    fn commit(&mut self, next: Config) -> bool {
        if !self.configs.save(&next) {
            return false;
        }
        self.config = next;
        if let Some(cb) = self.changed.as_mut() {
            cb();
        }
        true
    }
}

pub struct SearchKeys<K: KeyStore> {
    keys: K,
    cache: HashMap<SearchService, String>,
}

impl<K: KeyStore> SearchKeys<K> {
    pub fn new(keys: K) -> Self {
        Self {
            keys,
            cache: HashMap::new(),
        }
    }

    pub fn keys(&self) -> &K {
        &self.keys
    }

    pub fn store(&mut self, service: SearchService, key: &str) -> Result<(), SaveError> {
        if key.is_empty() {
            return Err(SaveError::Key);
        }
        self.keys
            .write(&search_key_entry(service), key)
            .map_err(save_error_of)?;
        self.cache.insert(service, key.to_owned());
        Ok(())
    }

    pub fn remove(&mut self, service: SearchService) -> Result<(), SaveError> {
        self.cache.remove(&service);
        match self.keys.remove(&search_key_entry(service)) {
            Ok(()) | Err(KeyError::NotFound) => Ok(()),
            Err(err) => Err(save_error_of(err)),
        }
    }

    pub fn read(&mut self, service: SearchService) -> Option<String> {
        if let Some(cached) = self.cache.get(&service) {
            return Some(cached.clone());
        }
        let key = self.keys.read(&search_key_entry(service)).ok()?;
        if key.is_empty() {
            return None;
        }
        self.cache.insert(service, key.clone());
        Some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MemoryConfigs {
        stored: Config,
        saves: usize,
        fail_save: bool,
    }

    impl ConfigStore for MemoryConfigs {
        fn load(&self) -> Config {
            self.stored.clone()
        }

        fn save(&mut self, config: &Config) -> bool {
            if self.fail_save {
                return false;
            }
            self.saves += 1;
            self.stored = config.clone();
            true
        }
    }

    #[derive(Default)]
    struct FakeKeys {
        keys: HashMap<String, String>,
        fail_with: Option<KeyError>,
        reads: usize,
    }

    impl KeyStore for FakeKeys {
        fn read(&mut self, id: &str) -> Result<String, KeyError> {
            self.reads += 1;
            if let Some(err) = self.fail_with {
                return Err(err);
            }
            self.keys.get(id).cloned().ok_or(KeyError::NotFound)
        }

        fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
            if let Some(err) = self.fail_with {
                return Err(err);
            }
            self.keys.insert(id.to_owned(), key.to_owned());
            Ok(())
        }

        fn remove(&mut self, id: &str) -> Result<(), KeyError> {
            if self.keys.remove(id).is_some() {
                Ok(())
            } else {
                Err(KeyError::NotFound)
            }
        }
    }

    fn open_router() -> Provider {
        let mut p = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
        p.models.push(Model {
            id: "a/model".to_owned(),
            name: "A".to_owned(),
            capabilities: Some(Capabilities {
                tools: true,
                vision: false,
                video: false,
                ..Capabilities::default()
            }),
            ..Model::default()
        });
        p
    }

    #[test]
    fn ai_config_role_without_model_uses_chat_model() {
        let mut config = Config::default();
        config.providers.push(open_router());
        assert_eq!(config.model_for(Role::Judge), None);
        config
            .roles
            .insert(Role::Chat, ModelRef::new("or", "a/model"));
        config
            .roles
            .insert(Role::Translator, ModelRef::new("or", "b/model"));
        assert_eq!(
            config.model_for(Role::Translator),
            Some(&ModelRef::new("or", "b/model"))
        );
        assert_eq!(
            config.model_for(Role::Judge),
            Some(&ModelRef::new("or", "a/model"))
        );
        config
            .roles
            .insert(Role::Reviewer, ModelRef::new("gone", "x"));
        assert_eq!(
            config.model_for(Role::Reviewer),
            Some(&ModelRef::new("or", "a/model"))
        );
    }

    #[test]
    fn ai_config_capabilities_priority_user_then_catalogue_then_provider() {
        let mut p = open_router();
        p.defaults = Capabilities {
            tools: false,
            vision: true,
            video: false,
            ..Capabilities::default()
        };
        assert_eq!(
            capabilities_of(&p, "a/model"),
            Capabilities {
                tools: true,
                vision: false,
                video: false,
                ..Capabilities::default()
            }
        );
        assert_eq!(
            capabilities_of(&p, "unknown"),
            Capabilities {
                tools: false,
                vision: true,
                video: false,
                ..Capabilities::default()
            }
        );
        p.capability_overrides.insert(
            "a/model".to_owned(),
            Capabilities {
                tools: false,
                vision: true,
                video: false,
                ..Capabilities::default()
            },
        );
        assert_eq!(
            capabilities_of(&p, "a/model"),
            Capabilities {
                tools: false,
                vision: true,
                video: false,
                ..Capabilities::default()
            }
        );
    }

    #[test]
    fn ai_config_cost_is_reported_else_price_times_tokens() {
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 500_000,
            cached_input_tokens: 400_000,
            ..Usage::default()
        };
        assert_eq!(cost_of(&usage, None), None);
        let price = Price {
            input: 3.0,
            output: 15.0,
            cached_input: Some(0.3),
            ..Price::default()
        };
        assert!(
            (cost_of(&usage, Some(&price)).unwrap() - (0.6 * 3.0 + 0.4 * 0.3 + 0.5 * 15.0)).abs()
                < 1e-12
        );
        let plain = Price {
            input: 2.0,
            output: 4.0,
            ..Price::default()
        };
        assert!((cost_of(&usage, Some(&plain)).unwrap() - 4.0).abs() < 1e-12);
        let reported = Usage {
            reported_cost: Some(0.0123),
            ..usage
        };
        assert!((cost_of(&reported, Some(&price)).unwrap() - 0.0123).abs() < 1e-12);
    }

    #[test]
    fn ai_config_ids_round_trip() {
        for role in ROLES {
            assert_eq!(role_from_id(role_id(role)), Some(role));
        }
        for wire in [
            Wire::ChatCompletions,
            Wire::Responses,
            Wire::AnthropicMessages,
            Wire::Gemini,
        ] {
            assert_eq!(wire_from_id(wire_id(wire)), Some(wire));
        }
        for preset in [
            Preset::OpenRouter,
            Preset::OpenAI,
            Preset::Anthropic,
            Preset::Gemini,
            Preset::Custom,
        ] {
            assert_eq!(preset_from_id(preset_id(preset)), Some(preset));
        }
        for kind in ALL_ERROR_KINDS {
            assert_eq!(error_kind_from_id(error_kind_id(kind)), Some(kind));
        }
        assert_eq!(error_kind_id(ErrorKind::RateLimited), "rateLimited");
        assert_eq!(stop_reason_from_id("toolUse"), Some(StopReason::ToolUse));
        assert_eq!(role_from_id("nope"), None);
    }

    #[test]
    fn ai_providers_added_only_once_key_is_in_keychain() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        providers.keys_mut().fail_with = Some(KeyError::Unavailable);
        assert_eq!(
            providers.add(open_router(), "sk-secret"),
            Err(SaveError::KeychainUnavailable)
        );
        assert!(!providers.enabled());
        assert_eq!(providers.configs().saves, 0);

        providers.keys_mut().fail_with = Some(KeyError::Denied);
        assert_eq!(
            providers.add(open_router(), "sk-secret"),
            Err(SaveError::KeychainDenied)
        );
        assert!(!providers.enabled());

        providers.keys_mut().fail_with = None;
        assert_eq!(providers.add(open_router(), ""), Err(SaveError::Key));
        assert_eq!(providers.add(open_router(), "sk-secret"), Ok(()));
        assert!(providers.enabled());
        assert_eq!(
            providers.keys().keys.get("or").map(String::as_str),
            Some("sk-secret")
        );
        assert_eq!(providers.configs().stored.providers.len(), 1);
        assert_eq!(
            providers.configs().stored.roles.get(&Role::Chat),
            Some(&ModelRef::new("or", "a/model"))
        );
    }

    #[test]
    fn multimodal_capabilities_infer_astra_gemini_and_claude_boundaries() {
        let openai = preset_provider(Preset::OpenAI, "oa", "OpenAI");
        let astra = effective_capabilities_of(&openai, "gpt-6.3-astra");
        assert!(astra.tools && astra.vision && astra.video && astra.audio && astra.reasoning);

        let gpt41 = effective_capabilities_of(&openai, "gpt-4.1");
        assert!(gpt41.tools && gpt41.vision && !gpt41.video && !gpt41.audio);

        let gemini = preset_provider(Preset::Gemini, "gem", "Gemini");
        for model in ["gemini-2.5-pro", "gemini-3.8-flash", "gemini-4-neon"] {
            let caps = effective_capabilities_of(&gemini, model);
            assert!(caps.tools && caps.vision && caps.video && caps.audio);
        }

        let anthropic = preset_provider(Preset::Anthropic, "ant", "Anthropic");
        let claude = effective_capabilities_of(&anthropic, "claude-sonnet-4-5");
        assert!(claude.tools && claude.vision && !claude.video && !claude.audio);
    }
}
