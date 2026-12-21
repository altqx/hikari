use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ai::config_store::JsonConfigStore;
use hikari_ai::features::{AiFeaturePorts, ConfigStoreFactory, SidecarHostFactory};
use hikari_ai::providers::ConfigStore;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::updater::{SidecarInstall, ai_auto_update_off_by_policy};
use hikari_ai::{AiApiHost, ApiCaller};

const POLICY_FILE: &str = "/etc/hikarisub/policy.json";

pub(crate) fn sidecar_ports(
    user_folder: Option<&Path>,
    hikari: Option<Arc<dyn AiApiHost>>,
    ports: &mut AiFeaturePorts,
) {
    if let Some(folder) = user_folder {
        let ai_dir = folder.join("ai");
        let providers = ai_dir.join("providers.json");
        let legacy = ai_dir.join("config.json");
        if !providers.exists() && legacy.exists() {
            let _ = fs::rename(&legacy, &providers);
        }
        ports.config_store = Some(Arc::new(move || {
            Box::new(JsonConfigStore::new(providers.clone())) as Box<dyn ConfigStore + Send>
        }) as ConfigStoreFactory);

        ports.sidecar_host = Some(Arc::new(move |install: &SidecarInstall| {
            let vendor = ai_dir.join("vendor");
            let _ = fs::create_dir_all(&vendor);
            let options = SidecarOptions {
                program: install.runtime.clone(),
                arguments: vec![
                    install.bundle.to_string_lossy().into_owned(),
                    "--vendor".to_owned(),
                    vendor.to_string_lossy().into_owned(),
                ],
                working_directory: Some(ai_dir.join("work")),
                sandbox: true,
                build_id: option_env!("HIKARI_AI_BUILD_ID")
                    .unwrap_or_default()
                    .to_owned(),
                hikari_api: Some(
                    serde_json::from_str(hikari_api::FROZEN_REFERENCE_JSON)
                        .expect("embedded reference-v1.json must be valid JSON"),
                ),
                ..SidecarOptions::default()
            };
            let mut caller = ApiCaller::new("ai", "AI", true);
            caller.skills = true;
            AiSidecarHost::new(options, hikari.clone(), caller)
        }) as SidecarHostFactory);
    }

    if let (Some(runtime), Some(bundle)) = (
        option_env!("HIKARI_AI_LOCAL_RUNTIME").filter(|v| !v.is_empty()),
        option_env!("HIKARI_AI_LOCAL_BUNDLE").filter(|v| !v.is_empty()),
    ) {
        ports.local_sidecar = Some(SidecarInstall {
            version: "0.0.0-dev".to_owned(),
            runtime: PathBuf::from(runtime),
            bundle: PathBuf::from(bundle),
            packages: Default::default(),
        });
    }

    ports.auto_update_off_by_policy = Some(Arc::new(|| {
        ai_auto_update_off_by_policy(
            env::var("HIKARI_AI_AUTO_UPDATE").ok().as_deref(),
            Path::new(POLICY_FILE),
        )
    }) as Arc<dyn Fn() -> bool + Send + Sync>);
}
