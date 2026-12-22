use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_api::AppPlaces;
use hikari_api::registry::ApiResult;
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_runtime::api_hosts::{PluginApiReach, PluginApiSession, PluginCallOutcome};
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::net::UreqTransport;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{PluginProgramContext, PluginPrograms};
use serde_json::{Map, Value};

/// Serves `files.*` and `programs.*` to a plugin under test, inside its data folder and the
/// folders a test script grants.
pub struct HarnessFiles {
    session: PluginApiSession,
    programs: Arc<PluginPrograms>,
    places: AppPlaces,
}

/// Where downloaded plugin programs are kept between test runs.
fn programs_root() -> PathBuf {
    std::env::var_os("HIKARI_PLUGIN_PROGRAMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hikari-test-plugin-programs"))
}

fn low_rights_helper() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    cfg!(windows).then(|| own.with_file_name("hikarisub-confine.exe"))
}

impl HarnessFiles {
    /// Downloads the manifest's programs if they are missing, then serves calls from `data_dir`.
    pub fn new(manifest: &Manifest, package_dir: &Path, data_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let root = programs_root();
        let transport = Arc::new(UreqTransport::new());
        if !manifest.programs.is_empty() {
            PluginProgramDownloads::new(root.clone(), transport.clone()).fetch(
                &manifest.id,
                manifest,
                true,
            )?;
        }
        let resolver = PluginProgramDownloads::new(root, transport);
        let context = PluginProgramContext {
            manifest: manifest.clone(),
            package_dir: package_dir.to_path_buf(),
            data_dir: data_dir.clone(),
            cache_dir: data_dir.join(".cache"),
            settings: Map::new(),
        };
        let places = AppPlaces {
            own: vec![package_dir.to_path_buf()],
            plugin_data: vec![data_dir.clone()],
            ..AppPlaces::default()
        };
        let plugin_id = manifest.id.clone();
        let programs = PluginPrograms::new(
            move |id| (id == plugin_id).then(|| context.clone()),
            move |id, run| resolver.file(id, run),
            ProgramConfinement {
                launcher: Arc::new(OsSandbox),
                network_allowed: Arc::new(|| true),
                low_rights_helper: low_rights_helper(),
                refused: Arc::new(|_, _| {}),
            },
            |_, _| {},
            |_| {},
        );
        Ok(Self {
            session: PluginApiSession::new(manifest, data_dir),
            programs: Arc::new(programs),
            places,
        })
    }

    pub fn grant(&mut self, permission: &str, folder: &Path, writable: bool) {
        self.session.grant(permission, folder, writable);
    }

    pub fn serves(operation: &str) -> bool {
        operation.starts_with("files.") || operation.starts_with("programs.")
    }

    pub fn api_call(&mut self, operation: &str, params: &Value) -> ApiResult {
        let reach = PluginApiReach {
            app_places: &|| self.places.clone(),
            documents: None,
            problems: None,
        };
        match self.session.call(&self.programs, reach, operation, params) {
            PluginCallOutcome::Done(result) => result,
            PluginCallOutcome::Run(run) => run.run(&self.programs),
        }
    }

    /// Answers `files.open` for the plugin's data folder or a granted folder, without a dialog.
    pub fn open(&mut self, params: &Value) -> Result<Value, String> {
        self.session.open(params)
    }

    pub fn end(&self) {
        self.programs.end_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn granted_folders_list_and_read_but_never_lead_outside() {
        let root = std::env::temp_dir().join(format!("hk-harness-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let granted = root.join("vale");
        fs::create_dir_all(granted.join("styles")).unwrap();
        fs::write(granted.join(".vale.ini"), "StylesPath = styles\n").unwrap();
        fs::write(root.join("secret.txt"), "no").unwrap();
        let manifest = Manifest {
            id: "com.example.vale".to_owned(),
            ..Manifest::default()
        };
        let mut files = HarnessFiles::new(&manifest, &root, root.join("data")).unwrap();
        files.grant("vale", &granted, false);

        let listed = files.api_call("files.list", &json!({})).unwrap();
        let folder = listed["folders"][0]["folder"].as_str().unwrap().to_owned();
        let entries = files
            .api_call("files.list", &json!({ "folder": folder, "path": "" }))
            .unwrap();
        let mut names: Vec<&str> = entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].as_str().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(names, [".vale.ini", "styles"]);

        let read = files
            .api_call(
                "files.read",
                &json!({ "folder": folder, "path": ".vale.ini", "encoding": "utf8" }),
            )
            .unwrap();
        assert_eq!(read["data"], "StylesPath = styles\n");

        let opened = files
            .open(&json!({ "place": "vale", "path": ".vale.ini" }))
            .unwrap();
        let read = files
            .api_call(
                "files.read",
                &json!({ "file": opened["file"], "encoding": "utf8" }),
            )
            .unwrap();
        assert_eq!(read["data"], "StylesPath = styles\n");

        assert!(
            files
                .api_call(
                    "files.read",
                    &json!({ "folder": folder, "path": "../secret.txt" })
                )
                .is_err()
        );
        assert!(
            files
                .open(&json!({ "place": "vale", "path": "../secret.txt" }))
                .is_err()
        );
        assert!(
            files
                .open(&json!({ "place": "elsewhere", "path": "x" }))
                .is_err()
        );
        let _ = fs::remove_dir_all(&root);
    }
    #[test]
    fn a_granted_folder_never_lets_a_plugin_write_where_code_runs_from() {
        let root = std::env::temp_dir().join(format!("hk-harness-guard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let package = root.join("package");
        fs::create_dir_all(&package).unwrap();
        let manifest = Manifest {
            id: "com.example.guard".to_owned(),
            ..Manifest::default()
        };
        let mut files = HarnessFiles::new(&manifest, &package, root.join("data")).unwrap();
        files.grant("everything", &root, true);
        let mut write = |place: &str, path: &str| {
            let opened = files
                .open(&json!({ "place": place, "path": path }))
                .unwrap();
            let params = json!({ "file": opened["file"], "data": "x", "encoding": "utf8" });
            files.api_call("files.write", &params)
        };

        let refused = write("everything", "package/plugin.wasm").unwrap_err();
        assert_eq!(refused.data["reason"], "user_only");
        assert!(!package.join("plugin.wasm").exists());

        write("everything", "notes.txt").unwrap();
        write("data", "state.json").unwrap();
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "x");
        assert_eq!(
            fs::read_to_string(root.join("data/state.json")).unwrap(),
            "x"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
