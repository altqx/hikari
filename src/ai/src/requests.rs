use crate::http_relay::{RelayTarget, RelayTargets, SearchAccess, provider_targets};
use crate::providers::{
    AiError, Capabilities, Citation, CitedSpan, Config, ConfigStore, ErrorKind, Finished, KeyStore,
    Model, Price, Provider, Providers, Role, SearchService, StopReason, StreamEvent, StreamId,
    ToolCall, Usage, error_kind_from_id, preset_id, search_service_id, stop_reason_from_id,
    wire_id,
};
use crate::sidecar_host::{SidecarError, SidecarFailure, WeakSidecarHost, rpc};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use url::Url;

pub type EventSink = Arc<dyn Fn(StreamEvent) + Send + Sync + 'static>;
pub type HostFor = Arc<dyn Fn() -> Option<WeakSidecarHost> + Send + Sync + 'static>;
pub type ProjectKeys = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync + 'static>;

pub type TranslateProgress = Arc<dyn Fn(&Value) + Send + Sync + 'static>;
pub type TranslateDone = Box<dyn FnOnce(Result<Value, AiError>) + Send + 'static>;

pub struct TranslateSink {
    pub progress: Option<TranslateProgress>,
    pub done: TranslateDone,
}

fn str_at(obj: &Value, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn i64_at(obj: &Value, key: &str) -> i64 {
    obj.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn f64_at(obj: &Value, key: &str) -> Option<f64> {
    obj.get(key).and_then(Value::as_f64)
}

fn provider_json(provider: &Provider, id: &str) -> Value {
    json!({
        "id": id,
        "preset": preset_id(provider.preset),
        "wire": wire_id(provider.wire),
        "baseUrl": provider.base_url,
    })
}

fn providers_json(
    config: &Config,
    search: Option<SearchService>,
    aliases: &[(String, String)],
) -> Value {
    let mut providers = Vec::with_capacity(config.providers.len() + aliases.len());
    for p in &config.providers {
        providers.push(provider_json(p, &p.id));
    }
    for (alias, provider_id) in aliases {
        if let Some(p) = config.provider(provider_id) {
            providers.push(provider_json(p, alias));
        }
    }
    let mut params = Map::new();
    params.insert("providers".to_owned(), Value::Array(providers));
    if let Some(svc) = search {
        params.insert("searchService".to_owned(), json!(search_service_id(svc)));
    }
    Value::Object(params)
}

fn offset_at(citation: &Value, key: &str) -> Option<usize> {
    let v = f64_at(citation, key)?;
    if v < 0.0 || v > usize::MAX as f64 || v.fract() != 0.0 {
        return None;
    }
    Some(v as usize)
}

/// Validates a UTF-16 code-unit citation span against `text`, rejecting out-of-range,
/// inverted, or surrogate-splitting offsets.
pub fn span_of(citation: &Value, text: &str) -> Option<CitedSpan> {
    let start = offset_at(citation, "start")?;
    let end = offset_at(citation, "end")?;
    let units: Vec<u16> = text.encode_utf16().collect();
    if start >= end || end > units.len() {
        return None;
    }
    let splits_surrogate =
        |at: usize| at > 0 && at < units.len() && (0xDC00..=0xDFFF).contains(&units[at]);
    if splits_surrogate(start) || splits_surrogate(end) {
        return None;
    }
    Some(CitedSpan { start, end })
}

pub fn usage_of(usage: &Value) -> Usage {
    Usage {
        input_tokens: i64_at(usage, "inputTokens"),
        output_tokens: i64_at(usage, "outputTokens"),
        cached_input_tokens: i64_at(usage, "cachedInputTokens"),
        cache_write_tokens: i64_at(usage, "cacheWriteTokens"),
        cache_write_hour_tokens: i64_at(usage, "cacheWriteHourTokens"),
        reported_cost: f64_at(usage, "reportedCost"),
    }
}

pub fn finished_of(result: &Value) -> Finished {
    let mut finished = Finished {
        reason: stop_reason_from_id(&str_at(result, "reason")).unwrap_or(StopReason::End),
        text: str_at(result, "text"),
        search_suggestions: str_at(result, "searchSuggestions"),
        ..Finished::default()
    };
    if let Some(calls) = result.get("toolCalls").and_then(Value::as_array) {
        for call in calls {
            finished.tool_calls.push(ToolCall {
                id: str_at(call, "id"),
                name: str_at(call, "name"),
                arguments_json: str_at(call, "argumentsJson"),
                signature: str_at(call, "signature"),
            });
        }
    }
    if let Some(usage) = result.get("usage") {
        finished.usage = usage_of(usage);
    }
    if let Some(cites) = result.get("citations").and_then(Value::as_array) {
        for c in cites {
            finished.citations.push(Citation {
                index: i64_at(c, "index") as i32,
                url: str_at(c, "url"),
                title: str_at(c, "title"),
                quote: str_at(c, "quote"),
                span: span_of(c, &finished.text),
            });
        }
    }
    if let Some(state) = result.get("providerState").filter(|v| v.is_object()) {
        finished.provider_state = serde_json::to_string(state).unwrap_or_default();
    }
    finished
}

fn capabilities_of(model: &Value) -> Option<Capabilities> {
    let c = model.get("capabilities")?.as_object()?;
    let flag = |key: &str| c.get(key).and_then(Value::as_bool).unwrap_or(false);
    Some(Capabilities {
        tools: flag("tools"),
        vision: flag("vision"),
        video: flag("video"),
        audio: flag("audio"),
        reasoning: flag("reasoning"),
        fast: flag("fast"),
    })
}

pub fn models_of(result: &Value) -> Vec<Model> {
    let mut models = Vec::new();
    let Some(arr) = result.get("models").and_then(Value::as_array) else {
        return models;
    };
    for m in arr {
        let id = str_at(m, "id");
        if id.is_empty() {
            continue;
        }
        let price = m.get("price").filter(|v| v.is_object()).map(|p| Price {
            input: f64_at(p, "input").unwrap_or(0.0),
            output: f64_at(p, "output").unwrap_or(0.0),
            cached_input: f64_at(p, "cachedInput"),
            cache_write: f64_at(p, "cacheWrite"),
            cache_write_hour: f64_at(p, "cacheWriteHour"),
        });
        let context_tokens = m.get("contextTokens").map(|_| i64_at(m, "contextTokens"));
        models.push(Model {
            id,
            name: str_at(m, "name"),
            capabilities: capabilities_of(m),
            price,
            context_tokens,
        });
    }
    models
}

pub fn request_error(failure: &SidecarFailure) -> AiError {
    if failure.error == SidecarError::Cancelled
        || (failure.error == SidecarError::Remote && failure.code == rpc::REQUEST_CANCELLED)
    {
        return AiError::new(ErrorKind::Cancelled);
    }
    if failure.error == SidecarError::Remote && failure.code == rpc::PROVIDER_FAILED {
        if failure.data.is_null() {
            return AiError::with_detail(ErrorKind::Server, failure.message.clone());
        }
        let kind = error_kind_from_id(&str_at(&failure.data, "kind")).unwrap_or(ErrorKind::Server);
        return AiError {
            kind,
            http_status: i64_at(&failure.data, "httpStatus") as i32,
            detail: str_at(&failure.data, "detail"),
        };
    }
    if failure.error == SidecarError::Remote {
        return AiError::with_detail(ErrorKind::Malformed, failure.message.clone());
    }
    AiError::with_detail(ErrorKind::Network, failure.message.clone())
}

struct PendingCompletion {
    sink: EventSink,
    host: Option<WeakSidecarHost>,
    request_id: u64,
    sent: bool,
}

struct PendingTranslation {
    sink: Option<TranslateSink>,
    host: Option<WeakSidecarHost>,
    request_id: u64,
}

#[derive(Clone)]
struct DraftProvider {
    provider: Provider,
    key: String,
    generation: u64,
}

#[derive(Clone)]
struct ProjectAlias {
    project: String,
    provider_id: String,
}

#[derive(Clone)]
struct SearchTest {
    typed_key: Option<String>,
    generation: u64,
}

struct RequestsState {
    next_id: StreamId,
    last_attempt: u64,
    caching: bool,
    web_search: bool,
    search_service: Option<SearchService>,
    project_keys: Option<ProjectKeys>,
    pending: HashMap<StreamId, PendingCompletion>,
    translations: HashMap<StreamId, PendingTranslation>,
    drafts: HashMap<String, DraftProvider>,
    aliases: HashMap<String, ProjectAlias>,
    alias_projects: Vec<String>,
    search_tests: HashMap<SearchService, SearchTest>,
}

struct RequestsCore<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    providers: Arc<Mutex<Providers<C, K>>>,
    host_for: HostFor,
    state: Mutex<RequestsState>,
}

/// Coordinates completion, translation, model-catalogue, and search-test calls over [`AiSidecarHost`].
pub struct AiRequests<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> {
    core: Arc<RequestsCore<C, K>>,
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> AiRequests<C, K> {
    pub fn new(providers: Arc<Mutex<Providers<C, K>>>, host_for: HostFor) -> Self {
        Self {
            core: Arc::new(RequestsCore {
                providers,
                host_for,
                state: Mutex::new(RequestsState {
                    next_id: 1,
                    last_attempt: 0,
                    caching: true,
                    web_search: false,
                    search_service: None,
                    project_keys: None,
                    pending: HashMap::new(),
                    translations: HashMap::new(),
                    drafts: HashMap::new(),
                    aliases: HashMap::new(),
                    alias_projects: Vec::new(),
                    search_tests: HashMap::new(),
                }),
            }),
        }
    }

    pub fn set_project_keys(&self, keys: ProjectKeys) {
        self.core.state.lock().expect("requests mutex").project_keys = Some(keys);
    }

    pub fn set_caching(&self, on: bool) {
        self.core.state.lock().expect("requests mutex").caching = on;
    }

    pub fn caching(&self) -> bool {
        self.core.state.lock().expect("requests mutex").caching
    }

    pub fn set_web_search(&self, on: bool, service: Option<SearchService>) {
        let mut st = self.core.state.lock().expect("requests mutex");
        st.web_search = on;
        st.search_service = service;
    }

    pub fn web_search(&self) -> bool {
        self.core.state.lock().expect("requests mutex").web_search
    }

    pub fn search_service(&self) -> Option<SearchService> {
        let st = self.core.state.lock().expect("requests mutex");
        if st.web_search {
            st.search_service
        } else {
            None
        }
    }

    pub fn search_access(&self, service: SearchService) -> Option<SearchAccess> {
        let st = self.core.state.lock().expect("requests mutex");
        if let Some(test) = st.search_tests.get(&service) {
            return Some(SearchAccess {
                typed_key: test.typed_key.clone(),
            });
        }
        if st.web_search && st.search_service == Some(service) {
            return Some(SearchAccess::default());
        }
        None
    }

    pub fn host(&self) -> Option<WeakSidecarHost> {
        let cfg = {
            let guard = self.core.providers.lock().expect("providers mutex");
            if !guard.enabled() {
                return None;
            }
            guard.config().clone()
        };
        self.connect_with(&cfg)
    }

    pub fn wire_provider(&self, provider_id: &str, project: &str) -> String {
        let (wired, changed) = {
            let mut st = self.core.state.lock().expect("requests mutex");
            let before = st.aliases.len();
            let wired = wire_provider_locked(&mut st, provider_id, project);
            (wired, st.aliases.len() != before)
        };
        if changed {
            let cfg = self
                .core
                .providers
                .lock()
                .expect("providers mutex")
                .config()
                .clone();
            let _ = self.connect_with(&cfg);
        }
        wired
    }

    pub fn complete(
        &self,
        role: Role,
        mut request: Value,
        sink: EventSink,
        project: &str,
    ) -> StreamId {
        let (id, enabled, model_ref) = {
            let mut st = self.core.state.lock().expect("requests mutex");
            let id = st.next_id;
            st.next_id += 1;
            let guard = self.core.providers.lock().expect("providers mutex");
            (id, guard.enabled(), guard.config().model_for(role).cloned())
        };
        if !enabled {
            sink(StreamEvent::Failed(AiError::new(ErrorKind::NoProvider)));
            return id;
        }
        let Some(model_ref) = model_ref else {
            sink(StreamEvent::Failed(AiError::new(ErrorKind::NoModel)));
            return id;
        };

        let (caching, web_search, provider_wire) = {
            let mut st = self.core.state.lock().expect("requests mutex");
            let wire = wire_provider_locked(&mut st, &model_ref.provider_id, project);
            (st.caching, st.web_search, wire)
        };
        if let Some(obj) = request.as_object_mut() {
            obj.insert("model".to_owned(), json!(model_ref.model_id));
            if !caching {
                obj.insert("caching".to_owned(), json!(false));
            }
            if !web_search {
                obj.remove("webSearch");
            }
        }

        let config = self
            .core
            .providers
            .lock()
            .expect("providers mutex")
            .config()
            .clone();
        let Some(host) = self.connect_with(&config) else {
            sink(StreamEvent::Failed(AiError::with_detail(
                ErrorKind::Network,
                "the AI sidecar is not installed",
            )));
            return id;
        };

        let weak = Arc::downgrade(&self.core);
        let params = json!({
            "stream": id,
            "providerId": provider_wire,
            "request": request,
        });
        {
            let mut st = self.core.state.lock().expect("requests mutex");
            st.pending.insert(
                id,
                PendingCompletion {
                    sink,
                    host: Some(host.clone()),
                    request_id: 0,
                    sent: true,
                },
            );
        }
        let req_id = host.request(
            "_hikari/complete",
            params,
            Box::new(move |res| {
                if let Some(core) = weak.upgrade() {
                    let event = match res {
                        Ok(val) => StreamEvent::Finished(finished_of(&val)),
                        Err(fail) => StreamEvent::Failed(request_error(&fail)),
                    };
                    core.end_completion(id, event);
                }
            }),
        );
        if let Some(req_id) = req_id {
            let mut st = self.core.state.lock().expect("requests mutex");
            if let Some(p) = st.pending.get_mut(&id) {
                p.request_id = req_id;
            }
        } else {
            self.core.end_completion(
                id,
                StreamEvent::Failed(AiError::with_detail(
                    ErrorKind::Network,
                    "the AI sidecar is not installed",
                )),
            );
        }
        id
    }

    pub fn request_translation(
        &self,
        mut params: Value,
        sink: TranslateSink,
        project: &str,
    ) -> StreamId {
        let (id, enabled) = {
            let mut st = self.core.state.lock().expect("requests mutex");
            let id = st.next_id;
            st.next_id += 1;
            let guard = self.core.providers.lock().expect("providers mutex");
            (id, guard.enabled())
        };
        if !enabled {
            (sink.done)(Err(AiError::new(ErrorKind::NoProvider)));
            return id;
        }
        {
            let mut st = self.core.state.lock().expect("requests mutex");
            if !st.caching
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert("caching".to_owned(), json!(false));
            }
            if let Some(models) = params.get_mut("models").and_then(Value::as_object_mut) {
                for (_, model_val) in models.iter_mut() {
                    if let Some(own) = model_val
                        .get("providerId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    {
                        let wire = wire_provider_locked(&mut st, &own, project);
                        if let Some(mobj) = model_val.as_object_mut() {
                            mobj.insert("providerId".to_owned(), json!(wire));
                        }
                    }
                }
            }
        }

        let config = self
            .core
            .providers
            .lock()
            .expect("providers mutex")
            .config()
            .clone();
        let Some(host) = self.connect_with(&config) else {
            (sink.done)(Err(AiError::with_detail(
                ErrorKind::Network,
                "the AI sidecar is not installed",
            )));
            return id;
        };

        if let Some(obj) = params.as_object_mut() {
            obj.insert("stream".to_owned(), json!(id));
        }

        let weak = Arc::downgrade(&self.core);
        {
            let mut st = self.core.state.lock().expect("requests mutex");
            st.translations.insert(
                id,
                PendingTranslation {
                    sink: Some(sink),
                    host: Some(host.clone()),
                    request_id: 0,
                },
            );
        }
        let req_id = host.request(
            "_hikari/translate",
            params,
            Box::new(move |res| {
                if let Some(core) = weak.upgrade() {
                    let done = {
                        let mut st = core.state.lock().expect("requests mutex");
                        st.translations.remove(&id).and_then(|t| t.sink)
                    };
                    if let Some(s) = done {
                        match res {
                            Ok(val) => (s.done)(Ok(val)),
                            Err(fail) => (s.done)(Err(request_error(&fail))),
                        }
                    }
                }
            }),
        );
        if let Some(req_id) = req_id {
            let mut st = self.core.state.lock().expect("requests mutex");
            if let Some(t) = st.translations.get_mut(&id) {
                t.request_id = req_id;
            }
        }
        id
    }

    pub fn cancel(&self, id: StreamId) {
        let cancel_target = {
            let st = self.core.state.lock().expect("requests mutex");
            if let Some(t) = st.translations.get(&id) {
                t.host.clone().map(|h| (h, t.request_id, true))
            } else if let Some(p) = st.pending.get(&id) {
                if p.sent {
                    p.host.clone().map(|h| (h, p.request_id, true))
                } else {
                    None
                }
            } else {
                return;
            }
        };
        if let Some((host, req_id, _)) = cancel_target {
            host.cancel(req_id);
        } else {
            self.core
                .end_completion(id, StreamEvent::Failed(AiError::new(ErrorKind::Cancelled)));
        }
    }

    pub fn refresh_models(
        &self,
        provider_id: &str,
        done: Box<dyn FnOnce(Option<AiError>) + Send + 'static>,
    ) {
        let (exists, has_key, config) = {
            let mut guard = self.core.providers.lock().expect("providers mutex");
            let exists = guard.config().provider(provider_id).is_some();
            let has_key = if exists {
                guard.read_key(provider_id).is_some()
            } else {
                false
            };
            (exists, has_key, guard.config().clone())
        };
        if !exists {
            done(Some(AiError::new(ErrorKind::NoProvider)));
            return;
        }
        if !has_key {
            done(Some(AiError::new(ErrorKind::Key)));
            return;
        }
        let Some(host) = self.connect_with(&config) else {
            done(Some(AiError::with_detail(
                ErrorKind::Network,
                "the AI sidecar is not installed",
            )));
            return;
        };
        let weak = Arc::downgrade(&self.core);
        let pid = provider_id.to_owned();
        host.request(
            "_hikari/models.list",
            json!({ "providerId": pid }),
            Box::new(move |res| {
                let Some(core) = weak.upgrade() else {
                    return;
                };
                match res {
                    Ok(val) => {
                        let models = models_of(&val);
                        core.providers
                            .lock()
                            .expect("providers mutex")
                            .set_models(&pid, models);
                        done(None);
                    }
                    Err(fail) => done(Some(request_error(&fail))),
                }
            }),
        );
    }

    pub fn probe(
        &self,
        provider: Provider,
        key: String,
        done: Box<dyn FnOnce(Result<Vec<Model>, AiError>) + Send + 'static>,
    ) {
        let mut config = self
            .core
            .providers
            .lock()
            .expect("providers mutex")
            .config()
            .clone();
        if let Some(existing) = config.providers.iter_mut().find(|p| p.id == provider.id) {
            *existing = provider.clone();
        } else {
            config.providers.push(provider.clone());
        }
        let Some(host) = self.connect_with(&config) else {
            done(Err(AiError::with_detail(
                ErrorKind::Network,
                "the AI sidecar is not installed",
            )));
            return;
        };
        let draft_gen = {
            let mut st = self.core.state.lock().expect("requests mutex");
            st.last_attempt += 1;
            let attempt_gen = st.last_attempt;
            st.drafts.insert(
                provider.id.clone(),
                DraftProvider {
                    provider: provider.clone(),
                    key,
                    generation: attempt_gen,
                },
            );
            attempt_gen
        };
        let weak = Arc::downgrade(&self.core);
        let pid = provider.id;
        host.request(
            "_hikari/models.list",
            json!({ "providerId": pid }),
            Box::new(move |res| {
                let Some(core) = weak.upgrade() else {
                    return;
                };
                {
                    let mut st = core.state.lock().expect("requests mutex");
                    if st.drafts.get(&pid).map(|d| d.generation) == Some(draft_gen) {
                        st.drafts.remove(&pid);
                    }
                }
                match res {
                    Ok(val) => done(Ok(models_of(&val))),
                    Err(fail) => done(Err(request_error(&fail))),
                }
            }),
        );
    }

    pub fn test_search(
        &self,
        service: SearchService,
        typed_key: Option<String>,
        done: Box<dyn FnOnce(Option<AiError>) + Send + 'static>,
    ) {
        let config = self
            .core
            .providers
            .lock()
            .expect("providers mutex")
            .config()
            .clone();
        let Some(host) = self.connect_with(&config) else {
            done(Some(AiError::with_detail(
                ErrorKind::Network,
                "the AI sidecar is not installed",
            )));
            return;
        };
        let test_gen = {
            let mut st = self.core.state.lock().expect("requests mutex");
            st.last_attempt += 1;
            let attempt_gen = st.last_attempt;
            st.search_tests.insert(
                service,
                SearchTest {
                    typed_key,
                    generation: attempt_gen,
                },
            );
            attempt_gen
        };
        let weak = Arc::downgrade(&self.core);
        host.request(
            "_hikari/search.test",
            json!({ "service": search_service_id(service) }),
            Box::new(move |res| {
                let Some(core) = weak.upgrade() else {
                    return;
                };
                {
                    let mut st = core.state.lock().expect("requests mutex");
                    if st.search_tests.get(&service).map(|t| t.generation) == Some(test_gen) {
                        st.search_tests.remove(&service);
                    }
                }
                match res {
                    Ok(_) => done(None),
                    Err(fail) => done(Some(request_error(&fail))),
                }
            }),
        );
    }

    pub fn end_conversation(&self, provider_id: &str, cache_key: &str, project: &str) {
        if cache_key.is_empty() {
            return;
        }
        let config = self
            .core
            .providers
            .lock()
            .expect("providers mutex")
            .config()
            .clone();
        if config.provider(provider_id).is_none() {
            return;
        }
        let sent = {
            let st = self.core.state.lock().expect("requests mutex");
            st.aliases
                .iter()
                .find(|(_, target)| target.project == project && target.provider_id == provider_id)
                .map(|(alias, _)| alias.clone())
                .unwrap_or_else(|| provider_id.to_owned())
        };
        if let Some(host) = self.connect_with(&config) {
            host.request(
                "_hikari/conversation.end",
                json!({ "providerId": sent, "cacheKey": cache_key }),
                Box::new(|_| {}),
            );
        }
    }

    pub fn relay_targets(&self) -> RelayTargets {
        let core = Arc::clone(&self.core);
        let saved = provider_targets(Arc::clone(&self.core.providers));
        Arc::new(move |target: &Value| {
            let kind = target.get("kind").and_then(Value::as_str);
            let id = target.get("id").and_then(Value::as_str);
            if kind == Some("provider")
                && let Some(id) = id
            {
                let (draft, alias, project_keys) = {
                    let st = core.state.lock().expect("requests mutex");
                    (
                        st.drafts.get(id).cloned(),
                        st.aliases.get(id).cloned(),
                        st.project_keys.clone(),
                    )
                };
                if let Some(d) = draft {
                    let base = Url::parse(&d.provider.base_url).map_err(|_| {
                        AiError::with_detail(ErrorKind::Rejected, "invalid endpoint")
                    })?;
                    return Ok(RelayTarget::new(base, d.key));
                }
                if let Some(a) = alias {
                    let provider = core
                        .providers
                        .lock()
                        .expect("providers mutex")
                        .config()
                        .provider(&a.provider_id)
                        .cloned();
                    let Some(provider) = provider else {
                        return Err(AiError::new(ErrorKind::NoProvider));
                    };
                    if let Some(key) = project_keys.and_then(|pk| pk(&a.project, &provider.id)) {
                        let base = Url::parse(&provider.base_url).map_err(|_| {
                            AiError::with_detail(ErrorKind::Rejected, "invalid endpoint")
                        })?;
                        return Ok(RelayTarget::new(base, key));
                    }
                    let mut own = target.clone();
                    if let Some(obj) = own.as_object_mut() {
                        obj.insert("id".to_owned(), json!(provider.id));
                    }
                    return saved(&own);
                }
            }
            saved(target)
        })
    }

    fn connect_with(&self, config: &Config) -> Option<WeakSidecarHost> {
        let host = (self.core.host_for)()?;
        let weak: Weak<RequestsCore<C, K>> = Arc::downgrade(&self.core);
        host.on_notification(Arc::new(move |method, params| {
            if let Some(core) = weak.upgrade() {
                core.receive_notification(method, params);
            }
        }));
        let (search, aliases) = {
            let st = self.core.state.lock().expect("requests mutex");
            let search = if st.web_search {
                st.search_service
            } else {
                None
            };
            let aliases: Vec<(String, String)> = st
                .aliases
                .iter()
                .map(|(a, t)| (a.clone(), t.provider_id.clone()))
                .collect();
            (search, aliases)
        };
        host.request(
            "_hikari/providers.set",
            providers_json(config, search, &aliases),
            Box::new(|_| {}),
        );
        Some(host)
    }
}

fn wire_provider_locked(st: &mut RequestsState, provider_id: &str, project: &str) -> String {
    if project.is_empty() {
        return provider_id.to_owned();
    }
    let has_project_key = st
        .project_keys
        .as_ref()
        .and_then(|pk| pk(project, provider_id))
        .is_some();
    if !has_project_key {
        return provider_id.to_owned();
    }
    let idx = if let Some(pos) = st.alias_projects.iter().position(|p| p == project) {
        pos
    } else {
        st.alias_projects.push(project.to_owned());
        st.alias_projects.len() - 1
    };
    let alias = format!("{provider_id}@p{}", idx + 1);
    st.aliases.entry(alias.clone()).or_insert(ProjectAlias {
        project: project.to_owned(),
        provider_id: provider_id.to_owned(),
    });
    alias
}

impl<C: ConfigStore + Send + 'static, K: KeyStore + Send + 'static> RequestsCore<C, K> {
    fn receive_notification(&self, method: &str, params: &Value) {
        if method == "_hikari/translate.progress" {
            let Some(stream) = params.get("stream").and_then(Value::as_u64) else {
                return;
            };
            let cb = self
                .state
                .lock()
                .expect("requests mutex")
                .translations
                .get(&stream)
                .and_then(|t| t.sink.as_ref())
                .and_then(|s| s.progress.clone());
            if let Some(cb) = cb {
                cb(params);
            }
            return;
        }
        if method != "session/update" {
            return;
        }
        let Some(stream) = params.get("stream").and_then(Value::as_u64) else {
            return;
        };
        let Some(update) = params.get("update") else {
            return;
        };
        let sink = self
            .state
            .lock()
            .expect("requests mutex")
            .pending
            .get(&stream)
            .map(|p| Arc::clone(&p.sink));
        let Some(sink) = sink else {
            return;
        };
        let kind = str_at(update, "kind");
        let index = i64_at(update, "index") as i32;
        match kind.as_str() {
            "text" => sink(StreamEvent::TextDelta(str_at(update, "text"))),
            "toolCall" => sink(StreamEvent::ToolCallStarted {
                index,
                id: str_at(update, "id"),
                name: str_at(update, "name"),
            }),
            "toolArguments" => sink(StreamEvent::ToolCallArguments {
                index,
                delta: str_at(update, "delta"),
            }),
            _ => {}
        }
    }

    fn end_completion(&self, id: StreamId, event: StreamEvent) {
        let sink = self
            .state
            .lock()
            .expect("requests mutex")
            .pending
            .remove(&id)
            .map(|p| p.sink);
        if let Some(sink) = sink {
            sink(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_failure_keeps_its_reason_with_and_without_data() {
        let failure = |data: Value| SidecarFailure {
            error: SidecarError::Remote,
            code: rpc::PROVIDER_FAILED,
            message: "the agent can't start at low rights".to_owned(),
            data,
        };
        let bare = request_error(&failure(Value::Null));
        assert_eq!(bare.kind, ErrorKind::Server);
        assert_eq!(bare.detail, "the agent can't start at low rights");

        let told = request_error(&failure(json!({
            "kind": "rateLimited",
            "httpStatus": 429,
            "detail": "",
        })));
        assert_eq!(told.kind, ErrorKind::RateLimited);
        assert_eq!((told.http_status, told.detail.as_str()), (429, ""));
    }
}
