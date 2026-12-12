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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub tools: bool,
    pub vision: bool,
    pub video: bool,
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
            provider.defaults = Capabilities {
                tools: false,
                vision: false,
                video: false,
            };
        }
        Preset::OpenAI => {
            provider.wire = Wire::Responses;
            provider.base_url = "https://api.openai.com/v1".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                video: false,
            };
        }
        Preset::Anthropic => {
            provider.wire = Wire::AnthropicMessages;
            provider.base_url = "https://api.anthropic.com/v1".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                video: false,
            };
        }
        Preset::Gemini => {
            provider.wire = Wire::Gemini;
            provider.base_url = "https://generativelanguage.googleapis.com/v1beta".to_owned();
            provider.defaults = Capabilities {
                tools: true,
                vision: true,
                video: true,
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

fn save_error_of(error: KeyError) -> SaveError {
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

        let mut next = self.config.clone();
        let existed = self.config.provider(&provider.id).is_some();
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
            if new_key.is_some() && !existed {
                let _ = self.keys.remove(&provider_id);
            }
            return Err(SaveError::Config);
        }

        if let Some(secret) = new_key {
            self.key_cache.insert(provider_id, secret.to_owned());
        } else if key.is_some() {
            self.key_cache.remove(&provider_id);
        }
        Ok(())
    }

    pub fn remove(&mut self, provider_id: &str) -> Result<(), SaveError> {
        let mut next = self.config.clone();
        next.providers.retain(|p| p.id != provider_id);
        next.roles
            .retain(|_, model| model.provider_id != provider_id);
        if !self.commit(next) {
            return Err(SaveError::Config);
        }
        self.key_cache.remove(provider_id);
        match self.keys.remove(provider_id) {
            Ok(()) | Err(KeyError::NotFound) => Ok(()),
            Err(err) => Err(save_error_of(err)),
        }
    }

    pub fn sign_out(&mut self, provider_id: &str) -> Result<(), SaveError> {
        if self.config.provider(provider_id).is_none() {
            return Ok(());
        }
        match self.keys.remove(provider_id) {
            Ok(()) | Err(KeyError::NotFound) => {}
            Err(err) => return Err(save_error_of(err)),
        }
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
            }),
            ..Model::default()
        });
        p
    }

    // parity: AiConfig.IsOffUntilAProviderIsAdded
    #[test]
    fn ai_config_is_off_until_a_provider_is_added() {
        let mut config = Config::default();
        assert!(!config.enabled());
        config.providers.push(open_router());
        assert!(config.enabled());
    }

    // parity: AiConfig.ARoleWithoutItsOwnModelUsesTheChatModel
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

    // parity: AiConfig.CapabilitiesComeFromTheUserThenTheCatalogueThenTheProvider
    #[test]
    fn ai_config_capabilities_priority_user_then_catalogue_then_provider() {
        let mut p = open_router();
        p.defaults = Capabilities {
            tools: false,
            vision: true,
            video: false,
        };
        assert_eq!(
            capabilities_of(&p, "a/model"),
            Capabilities {
                tools: true,
                vision: false,
                video: false
            }
        );
        assert_eq!(
            capabilities_of(&p, "unknown"),
            Capabilities {
                tools: false,
                vision: true,
                video: false
            }
        );
        p.capability_overrides.insert(
            "a/model".to_owned(),
            Capabilities {
                tools: false,
                vision: true,
                video: false,
            },
        );
        assert_eq!(
            capabilities_of(&p, "a/model"),
            Capabilities {
                tools: false,
                vision: true,
                video: false
            }
        );
    }

    // parity: AiConfig.CostIsTheProvidersFigureElseThePriceTimesTheTokens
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

    // parity: AiConfig.CacheWritesCostTheWritePriceAndReadsTheCachedPrice
    #[test]
    fn ai_config_cache_writes_and_reads_pricing() {
        let usage = Usage {
            input_tokens: 1_000_000,
            output_tokens: 0,
            cached_input_tokens: 500_000,
            cache_write_tokens: 300_000,
            cache_write_hour_tokens: 100_000,
            reported_cost: None,
        };
        let price = Price {
            input: 3.0,
            output: 15.0,
            cached_input: Some(0.3),
            cache_write: Some(3.75),
            cache_write_hour: Some(6.0),
        };
        assert!(
            (cost_of(&usage, Some(&price)).unwrap()
                - (0.2 * 3.0 + 0.5 * 0.3 + 0.2 * 3.75 + 0.1 * 6.0))
                .abs()
                < 1e-12
        );
        let no_write = Price {
            input: 3.0,
            output: 15.0,
            cached_input: Some(0.3),
            ..Price::default()
        };
        assert!(
            (cost_of(&usage, Some(&no_write)).unwrap() - (0.5 * 3.0 + 0.5 * 0.3)).abs() < 1e-12
        );
        let minutes_only = Price {
            cache_write_hour: None,
            ..price
        };
        assert!(
            (cost_of(&usage, Some(&minutes_only)).unwrap() - (0.2 * 3.0 + 0.5 * 0.3 + 0.3 * 3.75))
                .abs()
                < 1e-12
        );
    }

    // parity: AiConfig.IdsRoundTrip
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

    // parity: AiProvidersTest.AProviderIsAddedOnlyOnceItsKeyIsInTheKeychain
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

    // parity: AiProvidersTest.AKeylessLocalServerNeedsNoKeychain
    #[test]
    fn ai_providers_keyless_local_server_needs_no_keychain() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        providers.keys_mut().fail_with = Some(KeyError::Unavailable);
        let mut local = preset_provider(Preset::Custom, "ollama", "Ollama");
        local.base_url = "http://127.0.0.1:11434/v1".to_owned();
        assert_eq!(providers.add(local, ""), Ok(()));
        assert!(providers.assign(Role::Chat, ModelRef::new("ollama", "llama")));
        assert_eq!(providers.read_key("ollama").as_deref(), Some(""));
        assert_eq!(providers.keys().reads, 0);
    }

    // parity: AiProvidersTest.AKeyIsReadFromTheKeychainOnce
    #[test]
    fn ai_providers_key_read_from_keychain_once() {
        let mut configs = MemoryConfigs::default();
        configs.stored.providers.push(open_router());
        let mut keys = FakeKeys::default();
        keys.keys.insert("or".to_owned(), "sk-stored".to_owned());
        let mut providers = Providers::new(configs, keys);
        assert_eq!(providers.read_key("or").as_deref(), Some("sk-stored"));
        assert_eq!(providers.read_key("or").as_deref(), Some("sk-stored"));
        assert_eq!(providers.keys().reads, 1);
        assert_eq!(providers.read_key("nobody"), None);
    }

    // parity: AiProvidersTest.AMissingKeyReadsAsNone
    #[test]
    fn ai_providers_missing_key_reads_as_none() {
        let mut configs = MemoryConfigs::default();
        configs.stored.providers.push(open_router());
        let mut providers = Providers::new(configs, FakeKeys::default());
        assert_eq!(providers.read_key("or"), None);
    }

    // parity: AiProvidersTest.RemovingAProviderDropsItsKeyAndRoles
    #[test]
    fn ai_providers_removing_drops_key_and_roles() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        assert_eq!(providers.add(open_router(), "sk"), Ok(()));
        assert!(providers.assign(Role::Vision, ModelRef::new("or", "v")));
        assert!(!providers.assign(Role::Vision, ModelRef::new("nobody", "v")));
        assert_eq!(providers.remove("or"), Ok(()));
        assert!(!providers.enabled());
        assert!(providers.configs().stored.roles.is_empty());
        assert!(!providers.keys().keys.contains_key("or"));
    }

    // parity: AiProvidersTest.SigningOutDeletesTheKeyAndKeepsTheProviderAndItsRoles
    #[test]
    fn ai_providers_sign_out_deletes_key_and_keeps_provider_and_roles() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        let mut signed_in = open_router();
        signed_in.signed_in = true;
        assert_eq!(providers.add(signed_in, "sk-or-v1-signed"), Ok(()));
        assert!(providers.assign(Role::Vision, ModelRef::new("or", "v")));
        assert_eq!(providers.sign_out("or"), Ok(()));
        assert!(!providers.keys().keys.contains_key("or"));
        assert_eq!(providers.read_key("or"), None);
        assert_eq!(providers.configs().stored.providers.len(), 1);
        assert!(!providers.configs().stored.providers[0].signed_in);
        assert_eq!(
            providers.configs().stored.roles.get(&Role::Vision),
            Some(&ModelRef::new("or", "v"))
        );
    }

    // parity: AiProvidersTest.EditingAProviderKeepsItsPlaceRolesAndKeyUnlessGivenANewOne
    #[test]
    fn ai_providers_editing_keeps_place_roles_and_key_unless_replaced() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        assert_eq!(providers.add(open_router(), "sk-old"), Ok(()));
        let mut local = preset_provider(Preset::Custom, "ollama", "Ollama");
        local.base_url = "http://127.0.0.1:11434/v1".to_owned();
        assert_eq!(providers.add(local, ""), Ok(()));
        assert!(providers.assign(Role::Judge, ModelRef::new("or", "a/model")));

        let mut renamed = providers.config().provider("or").unwrap().clone();
        renamed.name = "My OpenRouter".to_owned();
        assert_eq!(providers.update(renamed.clone(), None), Ok(()));
        assert_eq!(providers.config().providers[0].name, "My OpenRouter");
        assert_eq!(providers.config().providers[1].id, "ollama");
        assert_eq!(
            providers.keys().keys.get("or").map(String::as_str),
            Some("sk-old")
        );
        assert_eq!(
            providers.configs().stored.roles.get(&Role::Judge),
            Some(&ModelRef::new("or", "a/model"))
        );

        assert_eq!(providers.update(renamed, Some("sk-new")), Ok(()));
        assert_eq!(
            providers.keys().keys.get("or").map(String::as_str),
            Some("sk-new")
        );
        assert_eq!(providers.read_key("or").as_deref(), Some("sk-new"));
        assert_eq!(providers.config().providers[0].id, "or");

        assert_eq!(
            providers.update(
                preset_provider(Preset::OpenAI, "nobody", "Nobody"),
                Some("sk")
            ),
            Err(SaveError::Config)
        );
        assert!(!providers.keys().keys.contains_key("nobody"));
    }

    // parity: AiProvidersTest.UnassigningARoleFallsBackToTheChatModel
    #[test]
    fn ai_providers_unassigning_role_falls_back_to_chat_model() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        assert_eq!(providers.add(open_router(), "sk"), Ok(()));
        assert!(providers.assign(Role::Reviewer, ModelRef::new("or", "b/model")));
        assert!(providers.unassign(Role::Reviewer));
        assert!(
            !providers
                .configs()
                .stored
                .roles
                .contains_key(&Role::Reviewer)
        );
        assert_eq!(
            providers.config().model_for(Role::Reviewer),
            Some(&ModelRef::new("or", "a/model"))
        );
    }

    // parity: AiProvidersTest.TheFirstCatalogueFillsAnEmptyChatRole
    #[test]
    fn ai_providers_first_catalogue_fills_empty_chat_role() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        let bare = preset_provider(Preset::Anthropic, "anthropic", "Anthropic");
        assert_eq!(providers.add(bare, "sk"), Ok(()));
        assert!(!providers.config().roles.contains_key(&Role::Chat));
        assert!(providers.set_models(
            "anthropic",
            vec![Model {
                id: "claude".to_owned(),
                name: "Claude".to_owned(),
                ..Model::default()
            }]
        ));
        assert_eq!(
            providers.configs().stored.roles.get(&Role::Chat),
            Some(&ModelRef::new("anthropic", "claude"))
        );
        assert!(providers.assign(Role::Chat, ModelRef::new("anthropic", "other")));
        assert!(providers.set_models(
            "anthropic",
            vec![Model {
                id: "claude".to_owned(),
                name: "Claude".to_owned(),
                ..Model::default()
            }]
        ));
        assert_eq!(
            providers.configs().stored.roles.get(&Role::Chat),
            Some(&ModelRef::new("anthropic", "other"))
        );
    }

    // parity: AiProvidersTest.ANewCatalogueKeepsTheUsersCorrections
    #[test]
    fn ai_providers_new_catalogue_keeps_users_corrections() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        assert_eq!(providers.add(open_router(), "sk"), Ok(()));
        assert!(providers.set_capabilities(
            "or",
            "b/model",
            Capabilities {
                tools: true,
                vision: true,
                video: false
            }
        ));
        assert!(providers.set_models(
            "or",
            vec![Model {
                id: "b/model".to_owned(),
                name: "B".to_owned(),
                ..Model::default()
            }]
        ));
        let p = providers.config().provider("or").unwrap();
        assert_eq!(p.models.len(), 1);
        assert_eq!(p.models[0].id, "b/model");
        assert_eq!(
            capabilities_of(p, "b/model"),
            Capabilities {
                tools: true,
                vision: true,
                video: false
            }
        );
        assert_eq!(&providers.configs().stored, providers.config());
        assert!(!providers.set_models("nobody", Vec::new()));
    }

    // parity: AiProvidersTest.AGeminiModelCanFillEveryRole
    #[test]
    fn ai_providers_gemini_model_fills_every_role() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        let google = preset_provider(Preset::Gemini, "google", "Google");
        assert_eq!(google.wire, Wire::Gemini);
        assert_eq!(
            google.base_url,
            "https://generativelanguage.googleapis.com/v1beta"
        );
        assert!(google.needs_key);
        assert_eq!(providers.add(google, "AIza-secret"), Ok(()));
        assert!(providers.set_models(
            "google",
            vec![Model {
                id: "gemini-x-flash".to_owned(),
                name: "Gemini X Flash".to_owned(),
                ..Model::default()
            }]
        ));
        let stored = providers.config().provider("google").unwrap();
        assert_eq!(
            capabilities_of(stored, "gemini-x-flash"),
            Capabilities {
                tools: true,
                vision: true,
                video: true
            }
        );
        for role in ROLES {
            assert!(providers.assign(role, ModelRef::new("google", "gemini-x-flash")));
            assert_eq!(
                providers.config().model_for(role),
                Some(&ModelRef::new("google", "gemini-x-flash"))
            );
        }
        assert_eq!(providers.read_key("google").as_deref(), Some("AIza-secret"));
    }

    // parity: AiProvidersTest.AConfigThatCannotBeSavedChangesNothing
    #[test]
    fn ai_providers_config_save_failure_changes_nothing() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        providers.configs_mut().fail_save = true;
        assert_eq!(providers.add(open_router(), "sk"), Err(SaveError::Config));
        assert!(!providers.enabled());
        assert!(!providers.keys().keys.contains_key("or"));
    }

    // parity: AiProvidersTest.EverySavedChangeIsObservedAndAFailedOneIsNot
    #[test]
    fn ai_providers_every_saved_change_observed_and_failed_not() {
        let mut providers = Providers::new(MemoryConfigs::default(), FakeKeys::default());
        let changes = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&changes);
        providers.observe(move || {
            observed.fetch_add(1, Ordering::Relaxed);
        });

        assert_eq!(providers.add(open_router(), "sk"), Ok(()));
        assert_eq!(changes.load(Ordering::Relaxed), 1);
        assert!(providers.set_models(
            "or",
            vec![Model {
                id: "b/model".to_owned(),
                name: "B".to_owned(),
                ..Model::default()
            }]
        ));
        assert!(providers.assign(Role::Vision, ModelRef::new("or", "b/model")));
        assert!(providers.unassign(Role::Vision));
        assert!(providers.set_capabilities(
            "or",
            "b/model",
            Capabilities {
                tools: true,
                vision: true,
                video: false
            }
        ));
        assert_eq!(changes.load(Ordering::Relaxed), 5);
        assert_eq!(providers.sign_out("or"), Ok(()));
        assert_eq!(providers.remove("or"), Ok(()));
        assert_eq!(changes.load(Ordering::Relaxed), 7);

        providers.configs_mut().fail_save = true;
        assert_eq!(providers.add(open_router(), "sk"), Err(SaveError::Config));
        assert_eq!(changes.load(Ordering::Relaxed), 7);
    }
}
