use std::sync::Arc;

use gpui::App;
use hikari_ai::features::AiFeatures;
use hikari_settings_ui::{ProjectKeyProvider, ProjectKeyProviders};

/// Lets Settings › Project › AI › Keys list the live AI providers, in Settings › AI order.
pub(crate) fn install(features: &AiFeatures, cx: &mut App) {
    let features = features.clone();
    cx.set_global(ProjectKeyProviders(Arc::new(move || {
        features
            .providers()
            .map(|providers| {
                let providers = providers.lock().expect("providers");
                providers
                    .config()
                    .providers
                    .iter()
                    .map(|p| ProjectKeyProvider {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        needs_key: p.needs_key,
                    })
                    .collect()
            })
            .unwrap_or_default()
    })));
}
