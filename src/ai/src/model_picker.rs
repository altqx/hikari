use crate::providers::Capabilities;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelCapabilityBadge {
    Vision,
    VideoAudio,
    Reasoning,
    Fast,
}

impl ModelCapabilityBadge {
    pub fn from_capabilities(caps: Capabilities) -> Vec<Self> {
        let mut badges = Vec::new();
        if caps.vision {
            badges.push(Self::Vision);
        }
        if caps.video || caps.audio {
            badges.push(Self::VideoAudio);
        }
        if caps.reasoning {
            badges.push(Self::Reasoning);
        }
        if caps.fast {
            badges.push(Self::Fast);
        }
        badges
    }

    pub fn search_keywords(self) -> &'static [&'static str] {
        match self {
            Self::Vision => &["vision", "image"],
            Self::VideoAudio => &["video", "audio", "multimodal"],
            Self::Reasoning => &["reasoning", "thinking", "effort"],
            Self::Fast => &["fast", "quick", "flash", "mini"],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelPickerModel {
    pub value: String,
    pub name: String,
    pub id: String,
    pub source: String,
    pub capabilities: Capabilities,
    pub context_tokens: Option<i64>,
    pub supports_effort: bool,
}

/// An agent's or provider's group in the model picker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelPickerGroup {
    pub name: String,
    pub key: String,
    pub agent_default: Option<ModelPickerModel>,
    pub models: Vec<ModelPickerModel>,
    pub blocked_by: String,
    pub blocked_row: String,
    pub loading: bool,
    pub failure: Option<String>,
}

/// The words of the picker's own rows; English unless the app gives its language's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerTexts {
    pub recent: String,
    pub agent_default: String,
    pub loading: String,
    pub failed: String,
    pub retry: String,
    pub settings: String,
    pub current: String,
}

impl Default for ModelPickerTexts {
    fn default() -> Self {
        Self {
            recent: "Recent".to_owned(),
            agent_default: "Agent default".to_owned(),
            loading: "Loading models…".to_owned(),
            failed: "Couldn’t load models".to_owned(),
            retry: "Try again".to_owned(),
            settings: "Settings › AI…".to_owned(),
            current: "current model".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelPickerRequest {
    pub texts: ModelPickerTexts,
    pub groups: Vec<ModelPickerGroup>,
    pub recent: Vec<String>,
    pub current: String,
    pub filter: String,
    pub empty_choice: Option<String>,
    pub settings_row: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPickerRowKind {
    Heading,
    Item,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelPickerItem {
    pub id: String,
    pub label: String,
    pub description: String,
    pub value: Option<String>,
    pub action: Option<String>,
    pub key: Option<String>,
    pub icon: Option<String>,
    pub tooltip: Option<String>,
    pub disabled: Option<String>,
    pub group: String,
    pub always_show: bool,
    pub capabilities: Capabilities,
    pub badges: Vec<ModelCapabilityBadge>,
    pub context_tokens: Option<i64>,
    pub supports_effort: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerRow {
    pub kind: ModelPickerRowKind,
    pub label: String,
    pub item: Option<ModelPickerItem>,
}

const NO_REASON: &str = " ";

fn fuzzy_matches(needle: &str, haystack: &str) -> bool {
    let query: Vec<char> = needle
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return true;
    }
    let mut q_idx = 0;
    for ch in haystack.chars().flat_map(char::to_lowercase) {
        if ch == query[q_idx] {
            q_idx += 1;
            if q_idx == query.len() {
                return true;
            }
        }
    }
    false
}

fn id_unless_name(model: &ModelPickerModel) -> String {
    if model.id == model.name {
        String::new()
    } else {
        model.id.clone()
    }
}

fn matches_group(filter: &str, group: &ModelPickerGroup) -> bool {
    !filter.trim().is_empty() && fuzzy_matches(filter, &group.name)
}

struct Builder<'a> {
    request: &'a ModelPickerRequest,
    group: String,
    items: Vec<ModelPickerItem>,
}

impl<'a> Builder<'a> {
    fn new(request: &'a ModelPickerRequest) -> Self {
        Self {
            request,
            group: String::new(),
            items: Vec::new(),
        }
    }

    fn group(&mut self, name: impl Into<String>) {
        self.group = name.into();
    }

    #[allow(clippy::too_many_arguments)]
    fn model(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        description: impl Into<String>,
        value: impl Into<String>,
        always_show: bool,
        capabilities: Capabilities,
        context_tokens: Option<i64>,
        supports_effort: bool,
    ) {
        let value = value.into();
        let is_current = value == self.request.current;
        let badges = ModelCapabilityBadge::from_capabilities(capabilities);
        self.items.push(ModelPickerItem {
            id: id.into(),
            label: label.into(),
            description: description.into(),
            value: Some(value),
            action: None,
            key: None,
            icon: is_current.then(|| "karaoke-check".to_owned()),
            tooltip: is_current.then(|| self.request.texts.current.clone()),
            disabled: None,
            group: self.group.clone(),
            always_show,
            capabilities,
            badges,
            context_tokens,
            supports_effort,
        });
    }

    fn disabled(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        reason: impl Into<String>,
    ) {
        let reason = reason.into();
        self.items.push(ModelPickerItem {
            id: id.into(),
            label: label.into(),
            description: String::new(),
            value: None,
            action: None,
            key: None,
            icon: None,
            tooltip: (reason != NO_REASON).then(|| reason.clone()),
            disabled: Some(reason),
            group: self.group.clone(),
            always_show: false,
            capabilities: Capabilities::default(),
            badges: Vec::new(),
            context_tokens: None,
            supports_effort: false,
        });
    }

    fn action(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        action: impl Into<String>,
        key: impl Into<String>,
        icon: Option<&str>,
    ) {
        self.items.push(ModelPickerItem {
            id: id.into(),
            label: label.into(),
            description: String::new(),
            value: None,
            action: Some(action.into()),
            key: Some(key.into()),
            icon: icon.map(str::to_owned),
            tooltip: None,
            disabled: None,
            group: self.group.clone(),
            always_show: false,
            capabilities: Capabilities::default(),
            badges: Vec::new(),
            context_tokens: None,
            supports_effort: false,
        });
    }
}

fn add_recent(request: &ModelPickerRequest, builder: &mut Builder<'_>) {
    let mut offered: Vec<(&ModelPickerModel, &str)> = Vec::new();
    for group in &request.groups {
        if !group.blocked_by.is_empty() {
            continue;
        }
        if let Some(ref agent_default) = group.agent_default {
            offered.push((agent_default, request.texts.agent_default.as_str()));
        }
        for model in &group.models {
            offered.push((model, model.name.as_str()));
        }
    }
    builder.group(request.texts.recent.as_str());
    for value in &request.recent {
        if let Some((model, label)) = offered.iter().find(|(m, _)| m.value == *value) {
            builder.model(
                format!("recent\t{value}"),
                *label,
                model.source.clone(),
                value.clone(),
                false,
                model.capabilities,
                model.context_tokens,
                model.supports_effort,
            );
        }
    }
}

fn add_group(request: &ModelPickerRequest, group: &ModelPickerGroup, builder: &mut Builder<'_>) {
    builder.group(group.name.clone());
    if !group.blocked_by.is_empty() {
        builder.action(
            format!("blocked\t{}", group.key),
            group.blocked_by.clone(),
            "settings",
            group.blocked_row.clone(),
            None,
        );
        return;
    }
    let always_show = matches_group(&request.filter, group);
    if let Some(ref agent_default) = group.agent_default {
        builder.model(
            agent_default.value.clone(),
            request.texts.agent_default.as_str(),
            String::new(),
            agent_default.value.clone(),
            always_show,
            agent_default.capabilities,
            agent_default.context_tokens,
            agent_default.supports_effort,
        );
    }
    for model in &group.models {
        builder.model(
            model.value.clone(),
            model.name.clone(),
            id_unless_name(model),
            model.value.clone(),
            always_show,
            model.capabilities,
            model.context_tokens,
            model.supports_effort,
        );
    }
    if group.loading && group.models.is_empty() {
        builder.disabled(
            format!("loading\t{}", group.key),
            request.texts.loading.as_str(),
            NO_REASON,
        );
    }
    if let Some(ref failure) = group.failure
        && !group.loading
    {
        builder.disabled(
            format!("failed\t{}", group.key),
            request.texts.failed.as_str(),
            failure.clone(),
        );
        builder.action(
            format!("retry\t{}", group.key),
            request.texts.retry.as_str(),
            "retry",
            group.key.clone(),
            Some("refresh"),
        );
    }
}

/// Builds the ordered list of quick-pick items for the AI model picker.
pub fn model_picker_items(request: &ModelPickerRequest) -> Vec<ModelPickerItem> {
    let mut builder = Builder::new(request);
    if let Some(ref empty) = request.empty_choice {
        builder.model(
            "empty",
            empty.clone(),
            String::new(),
            String::new(),
            false,
            Capabilities::default(),
            None,
            false,
        );
    }
    if request.filter.trim().is_empty() && !request.recent.is_empty() {
        add_recent(request, &mut builder);
    }
    for group in &request.groups {
        add_group(request, group, &mut builder);
    }
    if request.settings_row {
        builder.group(String::new());
        builder.action(
            "settings",
            request.texts.settings.as_str(),
            "settings",
            "ai",
            Some("settings"),
        );
    }
    builder.items
}

/// Filters [`model_picker_items`] preserving group order and inserting group heading rows.
pub fn filter_model_picker_rows(items: &[ModelPickerItem], filter: &str) -> Vec<ModelPickerRow> {
    let trimmed = filter.trim();
    let mut rows = Vec::new();
    let mut active_group = String::new();
    for item in items {
        let matches_badge = item.badges.iter().any(|badge| {
            badge
                .search_keywords()
                .iter()
                .any(|kw| fuzzy_matches(trimmed, kw))
        });
        let keep = trimmed.is_empty()
            || item.always_show
            || matches_badge
            || fuzzy_matches(trimmed, &item.label)
            || (!item.description.is_empty() && fuzzy_matches(trimmed, &item.description));
        if !keep {
            continue;
        }
        if !item.group.is_empty() && item.group != active_group {
            active_group = item.group.clone();
            rows.push(ModelPickerRow {
                kind: ModelPickerRowKind::Heading,
                label: active_group.clone(),
                item: None,
            });
        } else if item.group.is_empty() {
            active_group.clear();
        }
        rows.push(ModelPickerRow {
            kind: ModelPickerRowKind::Item,
            label: item.label.clone(),
            item: Some(item.clone()),
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_request() -> ModelPickerRequest {
        let claude = ModelPickerGroup {
            name: "Claude Code".to_owned(),
            key: "claude".to_owned(),
            agent_default: Some(ModelPickerModel {
                value: "agent:claude\t".to_owned(),
                name: "Claude Code".to_owned(),
                id: String::new(),
                source: "Claude Code".to_owned(),
                ..ModelPickerModel::default()
            }),
            models: vec![ModelPickerModel {
                value: "agent:claude\topus".to_owned(),
                name: "Opus".to_owned(),
                id: "opus".to_owned(),
                source: "Claude Code · Opus".to_owned(),
                ..ModelPickerModel::default()
            }],
            ..ModelPickerGroup::default()
        };
        let anthropic = ModelPickerGroup {
            name: "Anthropic".to_owned(),
            key: "anthropic".to_owned(),
            models: vec![
                ModelPickerModel {
                    value: "anthropic\tsonnet-4".to_owned(),
                    name: "Sonnet 4".to_owned(),
                    id: "sonnet-4".to_owned(),
                    source: "Anthropic".to_owned(),
                    ..ModelPickerModel::default()
                },
                ModelPickerModel {
                    value: "anthropic\tsame".to_owned(),
                    name: "same".to_owned(),
                    id: "same".to_owned(),
                    source: "Anthropic".to_owned(),
                    ..ModelPickerModel::default()
                },
            ],
            ..ModelPickerGroup::default()
        };
        let open_router = ModelPickerGroup {
            name: "OpenRouter".to_owned(),
            key: "or".to_owned(),
            models: vec![ModelPickerModel {
                value: "or\tsonnet-4".to_owned(),
                name: "Sonnet 4".to_owned(),
                id: "anthropic/sonnet-4".to_owned(),
                source: "OpenRouter".to_owned(),
                ..ModelPickerModel::default()
            }],
            ..ModelPickerGroup::default()
        };
        ModelPickerRequest {
            texts: ModelPickerTexts::default(),
            groups: vec![claude, anthropic, open_router],
            recent: Vec::new(),
            current: "anthropic\tsonnet-4".to_owned(),
            filter: String::new(),
            empty_choice: None,
            settings_row: true,
        }
    }

    fn shown(items: &[ModelPickerItem], filter: &str) -> Vec<String> {
        filter_model_picker_rows(items, filter)
            .into_iter()
            .map(|r| {
                if r.kind == ModelPickerRowKind::Heading {
                    format!("# {}", r.label)
                } else {
                    r.label
                }
            })
            .collect()
    }

    fn by_id<'a>(items: &'a [ModelPickerItem], id: &str) -> Option<&'a ModelPickerItem> {
        items.iter().find(|i| i.id == id)
    }

    #[test]
    fn model_picker_agents_then_providers_and_settings_last() {
        let items = model_picker_items(&sample_request());
        assert_eq!(
            shown(&items, ""),
            vec![
                "# Claude Code",
                "Agent default",
                "Opus",
                "# Anthropic",
                "Sonnet 4",
                "same",
                "# OpenRouter",
                "Sonnet 4",
                "Settings › AI…",
            ]
        );
        assert_eq!(
            by_id(&items, "anthropic\tsonnet-4").unwrap().description,
            "sonnet-4"
        );
        assert_eq!(by_id(&items, "anthropic\tsame").unwrap().description, "");
        let settings = by_id(&items, "settings").unwrap();
        assert_eq!(settings.action.as_deref(), Some("settings"));
        assert_eq!(settings.icon.as_deref(), Some("settings"));
        assert_eq!(settings.key.as_deref(), Some("ai"));
    }

    #[test]
    fn model_picker_current_model_marked_in_recent_and_group() {
        let mut r = sample_request();
        r.recent = vec!["anthropic\tsonnet-4".to_owned()];
        let items = model_picker_items(&r);
        for id in ["recent\tanthropic\tsonnet-4", "anthropic\tsonnet-4"] {
            let item = by_id(&items, id).unwrap();
            assert_eq!(item.icon.as_deref(), Some("karaoke-check"), "{id}");
            assert_eq!(item.tooltip.as_deref(), Some("current model"), "{id}");
        }
        assert!(by_id(&items, "or\tsonnet-4").unwrap().icon.is_none());
    }

    #[test]
    fn model_picker_recent_shows_source_drops_gone_and_hides_while_typing() {
        let mut r = sample_request();
        r.recent = vec![
            "agent:claude\topus".to_owned(),
            "gone\tx".to_owned(),
            "or\tsonnet-4".to_owned(),
            "agent:claude\t".to_owned(),
        ];
        let items = model_picker_items(&r);
        assert_eq!(
            &shown(&items, "")[..5],
            [
                "# Recent",
                "Opus",
                "Sonnet 4",
                "Agent default",
                "# Claude Code"
            ]
        );
        assert_eq!(
            by_id(&items, "recent\tagent:claude\topus")
                .unwrap()
                .description,
            "Claude Code · Opus"
        );
        assert_eq!(
            by_id(&items, "recent\tor\tsonnet-4").unwrap().description,
            "OpenRouter"
        );
        assert_eq!(
            by_id(&items, "recent\tagent:claude\t").unwrap().description,
            "Claude Code"
        );
        assert!(by_id(&items, "recent\tgone\tx").is_none());

        r.filter = "opus".to_owned();
        assert_eq!(
            shown(&model_picker_items(&r), &r.filter),
            vec!["# Claude Code", "Opus"]
        );
    }

    #[test]
    fn model_picker_typing_matches_name_id_and_provider_keeping_groups() {
        let mut r = sample_request();
        r.filter = "sonnet".to_owned();
        assert_eq!(
            shown(&model_picker_items(&r), &r.filter),
            vec!["# Anthropic", "Sonnet 4", "# OpenRouter", "Sonnet 4"]
        );
        r.filter = "anthropic/".to_owned();
        assert_eq!(
            shown(&model_picker_items(&r), &r.filter),
            vec!["# OpenRouter", "Sonnet 4"]
        );
        r.filter = "openrouter".to_owned();
        assert_eq!(
            shown(&model_picker_items(&r), &r.filter),
            vec!["# OpenRouter", "Sonnet 4"]
        );
        r.filter = "zzz".to_owned();
        assert!(shown(&model_picker_items(&r), &r.filter).is_empty());
    }

    #[test]
    fn model_picker_blocked_group_shows_only_settings_row() {
        let mut r = sample_request();
        r.groups[1].blocked_by = "Add a key for Anthropic…".to_owned();
        r.groups[1].blocked_row = "ai.provider.anthropic".to_owned();
        let items = model_picker_items(&r);
        assert_eq!(
            &shown(&items, "")[3..5],
            ["# Anthropic", "Add a key for Anthropic…"]
        );
        let blocked = by_id(&items, "blocked\tanthropic").unwrap();
        assert_eq!(blocked.action.as_deref(), Some("settings"));
        assert_eq!(blocked.key.as_deref(), Some("ai.provider.anthropic"));
        assert!(by_id(&items, "anthropic\tsonnet-4").is_none());
    }

    #[test]
    fn model_picker_loading_and_failed_agent_rows() {
        let mut r = sample_request();
        r.groups[0].models.clear();
        r.groups[0].loading = true;
        let items = model_picker_items(&r);
        assert_eq!(
            &shown(&items, "")[..3],
            ["# Claude Code", "Agent default", "Loading models…"]
        );
        assert!(
            by_id(&items, "loading\tclaude")
                .unwrap()
                .disabled
                .as_deref()
                .is_some_and(|s| !s.is_empty())
        );

        let mut r = sample_request();
        r.groups[0].failure = Some("It took longer than 30 seconds.".to_owned());
        let items = model_picker_items(&r);
        assert_eq!(
            &shown(&items, "")[..5],
            [
                "# Claude Code",
                "Agent default",
                "Opus",
                "Couldn’t load models",
                "Try again",
            ]
        );
        let failed = by_id(&items, "failed\tclaude").unwrap();
        let reason = Some("It took longer than 30 seconds.");
        assert_eq!(failed.disabled.as_deref(), reason);
        assert_eq!(failed.tooltip.as_deref(), reason);
        let retry = by_id(&items, "retry\tclaude").unwrap();
        assert_eq!(retry.action.as_deref(), Some("retry"));
        assert_eq!(retry.key.as_deref(), Some("claude"));
        assert_eq!(retry.icon.as_deref(), Some("refresh"));
    }

    #[test]
    fn model_picker_role_picker_starts_with_empty_choice_and_no_settings_row() {
        let mut r = sample_request();
        r.groups.remove(0);
        r.settings_row = false;
        r.empty_choice = Some("Same as chat".to_owned());
        r.current.clear();
        let items = model_picker_items(&r);
        assert_eq!(
            shown(&items, ""),
            vec![
                "Same as chat",
                "# Anthropic",
                "Sonnet 4",
                "same",
                "# OpenRouter",
                "Sonnet 4",
            ]
        );
        let empty = by_id(&items, "empty").unwrap();
        assert_eq!(empty.value.as_deref(), Some(""));
        assert_eq!(empty.icon.as_deref(), Some("karaoke-check"));
    }

    #[test]
    fn capability_badges_derive_and_filter_models() {
        let mut r = sample_request();
        r.groups[1].models[0].capabilities = Capabilities {
            tools: true,
            vision: true,
            video: false,
            audio: false,
            reasoning: true,
            fast: false,
        };
        r.groups[1].models[0].supports_effort = true;
        r.groups[2].models[0].capabilities = Capabilities {
            tools: true,
            vision: true,
            video: true,
            audio: true,
            reasoning: false,
            fast: true,
        };
        let items = model_picker_items(&r);
        let sonnet = by_id(&items, "anthropic\tsonnet-4").unwrap();
        assert_eq!(
            sonnet.badges,
            vec![
                ModelCapabilityBadge::Vision,
                ModelCapabilityBadge::Reasoning
            ]
        );
        assert!(sonnet.supports_effort);
        let or_model = by_id(&items, "or\tsonnet-4").unwrap();
        assert_eq!(
            or_model.badges,
            vec![
                ModelCapabilityBadge::Vision,
                ModelCapabilityBadge::VideoAudio,
                ModelCapabilityBadge::Fast,
            ]
        );
        assert_eq!(shown(&items, "video"), vec!["# OpenRouter", "Sonnet 4"]);
        assert_eq!(shown(&items, "reasoning"), vec!["# Anthropic", "Sonnet 4"]);
    }
}
