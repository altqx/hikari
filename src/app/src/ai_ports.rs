use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ai::config_store::JsonConfigStore;
use hikari_ai::features::{AiFeaturePorts, ConfigStoreFactory, SidecarHostFactory};
use hikari_ai::providers::ConfigStore;
use hikari_ai::sandbox::{Sandbox, SandboxLauncher, SandboxProfile};
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ai::updater::{SidecarInstall, ai_auto_update_off_by_policy};
use hikari_ai::{AiApiHost, ApiCaller};
use hikari_os_hooks::{OsSandbox, OwnProfile, profile_name};

const POLICY_FILE: &str = "/etc/hikarisub/policy.json";

fn runs(install: &SidecarInstall) -> bool {
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt as _;
        fs::metadata(&install.runtime)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    #[cfg(not(unix))]
    let executable = install.runtime.is_file();
    executable && install.bundle.is_file()
}

/// The folders qt-final's sidecar may reach, and no network: its requests go through the app's relay.
fn sidecar_profile(install: &SidecarInstall, work: &Path, vendor: &Path) -> SandboxProfile {
    let folder = |file: &Path| {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        file.parent().map(Path::to_path_buf)
    };
    SandboxProfile {
        name: profile_name(OwnProfile::Sidecar).to_owned(),
        read_execute: [&install.runtime, &install.bundle]
            .into_iter()
            .filter_map(|file| folder(file))
            .collect(),
        read_write: vec![work.to_path_buf(), vendor.to_path_buf()],
        network: false,
        ..SandboxProfile::default()
    }
}

pub(crate) fn sidecar_ports(
    user_folder: Option<&Path>,
    hikari: Option<Arc<dyn AiApiHost>>,
    ports: &mut AiFeaturePorts,
) {
    let launcher: Arc<dyn SandboxLauncher> = Arc::new(OsSandbox);
    ports.sandbox_launcher = Some(Arc::clone(&launcher));
    let files = Arc::clone(&launcher);
    ports.file_sandbox_missing = Some(Arc::new(move || {
        let coverage = files.system_coverage(true);
        if coverage.files {
            Vec::new()
        } else {
            vec![coverage.missing]
        }
    }));
    if let Some(folder) = user_folder {
        let ai_dir = folder.join("ai");
        ports.clips_dir = Some(ai_dir.join("clips"));
        let providers = ai_dir.join("providers.json");
        let legacy = ai_dir.join("config.json");
        if !providers.exists() && legacy.exists() {
            let _ = fs::rename(&legacy, &providers);
        }
        ports.config_store = Some(Arc::new(move || {
            Box::new(JsonConfigStore::new(providers.clone())) as Box<dyn ConfigStore + Send>
        }) as ConfigStoreFactory);

        ports.sidecar_host = Some(Arc::new(move |install: &SidecarInstall| {
            if !runs(install) {
                return None;
            }
            let work = ai_dir.join("work");
            let vendor = ai_dir.join("vendor");
            let _ = fs::create_dir_all(&vendor);
            let options = SidecarOptions {
                program: install.runtime.clone(),
                arguments: vec![
                    install.bundle.to_string_lossy().into_owned(),
                    "--vendor".to_owned(),
                    vendor.to_string_lossy().into_owned(),
                ],
                sandbox: Some(Sandbox {
                    profile: sidecar_profile(install, &work, &vendor),
                    launcher: Arc::clone(&launcher),
                }),
                working_directory: Some(work),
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
            Some(AiSidecarHost::new(options, hikari.clone(), caller))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidecar_reaches_only_its_own_folders_and_no_network() {
        let install = SidecarInstall {
            version: "1.0.0".to_owned(),
            runtime: PathBuf::from("/u/ai/sidecar/runtime/1/hikari-ai-runtime"),
            bundle: PathBuf::from("/u/ai/sidecar/bundle/1.0.0/hikari-ai.js"),
            packages: Default::default(),
        };
        let profile = sidecar_profile(&install, Path::new("/u/ai/work"), Path::new("/u/ai/vendor"));
        let absolute = |path: &str| std::path::absolute(path).unwrap();
        assert_eq!(
            profile,
            SandboxProfile {
                name: "HikariSub.AI.Sidecar".to_owned(),
                read_execute: vec![
                    absolute("/u/ai/sidecar/runtime/1"),
                    absolute("/u/ai/sidecar/bundle/1.0.0"),
                ],
                read_write: vec![PathBuf::from("/u/ai/work"), PathBuf::from("/u/ai/vendor")],
                network: false,
                ..SandboxProfile::default()
            }
        );
    }
}
