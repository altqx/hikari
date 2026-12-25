use super::AiSettingsController;
use crate::agent_controller::model_value;
use crate::model_picker::{
    ModelPickerGroup, ModelPickerItem, ModelPickerModel, ModelPickerRequest, model_picker_items,
};
use crate::providers::{
    Config, Model, ModelRef, Provider, ROLES, Role, capabilities_of, effective_capabilities_of,
    role_from_id, role_id, supports_reasoning_effort,
};
use std::collections::BTreeMap;

fn model_name(model: &Model) -> &str {
    if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    }
}

fn picker_group(role: Role, provider: &Provider) -> ModelPickerGroup {
    ModelPickerGroup {
        name: provider.name.clone(),
        key: provider.id.clone(),
        models: provider
            .models
            .iter()
            .filter(|model| role != Role::Vision || capabilities_of(provider, &model.id).vision)
            .map(|model| {
                let model_ref = ModelRef::new(&provider.id, &model.id);
                let capabilities = effective_capabilities_of(provider, &model.id);
                let supports_effort = supports_reasoning_effort(&model_ref, capabilities);
                ModelPickerModel {
                    value: model_value(&model_ref),
                    name: model_name(model).to_owned(),
                    id: model.id.clone(),
                    source: provider.name.clone(),
                    capabilities,
                    context_tokens: model.context_tokens,
                    supports_effort,
                }
            })
            .collect(),
        ..ModelPickerGroup::default()
    }
}

impl AiSettingsController {
    fn provider_config(&self) -> Option<Config> {
        let providers = self.features.providers()?;
        let config = providers.lock().expect("prov").config().clone();
        Some(config)
    }

    pub fn roles(&self) -> BTreeMap<String, String> {
        let config = self.provider_config().unwrap_or_default();
        ROLES
            .into_iter()
            .map(|role| {
                let value = config.roles.get(&role).map(model_value);
                (role_id(role).to_owned(), value.unwrap_or_default())
            })
            .collect()
    }

    /// The model a role value names, as "Model · Provider"; `None` when that model is gone.
    pub fn model_label(&self, value: &str) -> Option<String> {
        let (provider_id, model_id) = value.split_once('\t')?;
        let config = self.provider_config()?;
        let provider = config.provider(provider_id)?;
        let model = provider.models.iter().find(|model| model.id == model_id)?;
        Some(format!("{} · {}", model_name(model), provider.name))
    }

    /// Fills `request` with every provider's models; for Vision only those that read images.
    pub fn role_picker_items(
        &self,
        role: Role,
        request: ModelPickerRequest,
    ) -> Vec<ModelPickerItem> {
        let config = self.provider_config().unwrap_or_default();
        model_picker_items(&ModelPickerRequest {
            groups: config
                .providers
                .iter()
                .map(|provider| picker_group(role, provider))
                .collect(),
            ..request
        })
    }

    pub fn apply_roles(&self, roles: &BTreeMap<String, String>) -> bool {
        let Some(providers) = self.features.providers() else {
            return false;
        };
        let changed = {
            let mut providers = providers.lock().expect("prov");
            let mut changed = false;
            for (role, value) in roles {
                let Some(role) = role_from_id(role) else {
                    continue;
                };
                let current = providers.config().roles.get(&role).cloned();
                if value.is_empty() {
                    if role != Role::Chat && current.is_some() {
                        changed |= providers.unassign(role);
                    }
                } else if let Some((provider_id, model_id)) = value.split_once('\t')
                    && !provider_id.is_empty()
                {
                    let next = ModelRef::new(provider_id, model_id);
                    if current.as_ref() != Some(&next) {
                        changed |= providers.assign(role, next);
                    }
                }
            }
            changed
        };
        if changed {
            self.emit();
        }
        changed
    }

    /// Asks every provider for its models again, which also tests its key.
    pub fn refresh_models_in_background(&self) {
        for provider in self.provider_config().unwrap_or_default().providers {
            self.test_provider_in_background(&provider.id);
        }
    }
}
