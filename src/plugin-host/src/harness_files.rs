use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_api::folder::path_inside;
use hikari_api::host::{ApiHost, FileHost, ProgramCall, ProgramHost};
use hikari_api::registry::{Api, ApiResult, Caller, fail, fail_with};
use hikari_plugin_protocol::manifest::Manifest;
use hikari_plugin_runtime::net::UreqTransport;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{
    HandedFile, NoopSandbox, PluginProgramContext, PluginPrograms, ProgramCaller, ProgramEncoding,
    ProgramError, ProgramRunRequest,
};
use serde_json::{Map, Value, json};

const PLACE_DATA: &str = "data";

struct DiskFiles;

impl FileHost for DiskFiles {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(at_most as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        Path::new(path)
            .parent()
            .is_none_or(|parent| fs::create_dir_all(parent).is_ok())
            && fs::write(path, bytes).is_ok()
    }
}

struct Programs<'a>(&'a PluginPrograms);

fn program_failure(err: &ProgramError) -> ApiResult {
    let message = match err {
        ProgramError::NotGranted(m)
        | ProgramError::NotFound(m)
        | ProgramError::InvalidParams(m) => m.clone(),
        ProgramError::Unavailable { message, .. } | ProgramError::Refused { message, .. } => {
            message.clone()
        }
    };
    match err.reason() {
        Some(reason) => fail_with(err.code(), message, json!({ "reason": reason })),
        None => fail(err.code(), message),
    }
}

fn caller_of(caller: &Caller) -> ProgramCaller {
    ProgramCaller {
        id: caller.id.clone(),
        programs: caller.programs,
    }
}

fn request_of(call: ProgramCall) -> ProgramRunRequest {
    let encoding = if call.base64 {
        ProgramEncoding::Base64
    } else {
        ProgramEncoding::Utf8
    };
    ProgramRunRequest {
        program: call.program,
        args: call.args,
        files: call
            .files
            .into_iter()
            .map(|f| HandedFile {
                path: PathBuf::from(f.path),
                writable: f.writable,
            })
            .collect(),
        stdin: if call.base64 {
            hikari_base64::encode(&call.input)
        } else {
            String::from_utf8_lossy(&call.input).into_owned()
        },
        encoding,
        timeout_ms: u64::try_from(call.timeout_ms).ok(),
    }
}

impl ProgramHost for Programs<'_> {
    fn run(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult {
        match self.0.run(&caller_of(caller), &request_of(call)) {
            Ok(out) => Ok(json!({
                "exitCode": out.exit_code,
                "stdout": out.stdout,
                "stderr": out.stderr,
                "encoding": out.encoding.as_str(),
            })),
            Err(err) => program_failure(&err),
        }
    }

    fn start(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult {
        match self.0.start(&caller_of(caller), &request_of(call)) {
            Ok(process) => Ok(json!({ "process": process })),
            Err(err) => program_failure(&err),
        }
    }

    fn send(&mut self, caller: &Caller, process: &str, data: &str, close: bool) -> ApiResult {
        let data = (!data.is_empty()).then_some(data);
        match self.0.send(
            &caller_of(caller),
            process,
            data,
            ProgramEncoding::Utf8,
            close,
        ) {
            Ok(()) => Ok(json!({})),
            Err(err) => program_failure(&err),
        }
    }

    fn stop(&mut self, caller: &Caller, process: &str) -> ApiResult {
        match self.0.stop(&caller_of(caller), process) {
            Ok(()) => Ok(json!({})),
            Err(err) => program_failure(&err),
        }
    }
}

/// Serves `files.*` and `programs.*` to a plugin under test, inside its data folder and the
/// folders a test script grants.
pub struct HarnessFiles {
    api: Api,
    caller: Caller,
    data_dir: PathBuf,
    granted: HashMap<String, (PathBuf, bool)>,
    programs: Arc<PluginPrograms>,
}

/// Where downloaded plugin programs are kept between test runs.
fn programs_root() -> PathBuf {
    std::env::var_os("HIKARI_PLUGIN_PROGRAMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("hikari-test-plugin-programs"))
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
        let plugin_id = manifest.id.clone();
        let programs = PluginPrograms::new(
            move |id| (id == plugin_id).then(|| context.clone()),
            move |id, run| resolver.file(id, run),
            Arc::new(NoopSandbox),
            |_, _| {},
            |_| {},
        );
        Ok(Self {
            api: Api::new(),
            caller: Caller {
                id: format!("plugin:{}", manifest.id),
                label: manifest.name.clone(),
                programs: manifest.permissions.programs.is_some(),
                ..Caller::default()
            },
            data_dir,
            granted: HashMap::new(),
            programs: Arc::new(programs),
        })
    }

    pub fn grant(&mut self, permission: &str, folder: &Path, writable: bool) {
        let path = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        self.api
            .grant_folder(&self.caller.id, &path.to_string_lossy(), writable);
        self.granted.insert(permission.to_owned(), (path, writable));
    }

    pub fn serves(operation: &str) -> bool {
        operation.starts_with("files.") || operation.starts_with("programs.")
    }

    pub fn api_call(&mut self, operation: &str, params: &Value) -> ApiResult {
        let mut files = DiskFiles;
        let mut programs = Programs(&self.programs);
        let mut host = ApiHost {
            files: Some(&mut files),
            programs: Some(&mut programs),
            ..ApiHost::default()
        };
        self.api.call(&mut host, &self.caller, operation, params)
    }

    /// Answers `files.open` for the plugin's data folder or a granted folder, without a dialog.
    pub fn open(&mut self, params: &Value) -> Result<Value, String> {
        let place = params.get("place").and_then(Value::as_str).unwrap_or("");
        let rel = params.get("path").and_then(Value::as_str).unwrap_or("");
        let (root, writable) = if place == PLACE_DATA {
            (self.data_dir.clone(), true)
        } else {
            self.granted
                .get(place)
                .cloned()
                .ok_or_else(|| format!("no folder is granted for “{place}”"))?
        };
        let path = path_inside(&root, rel)?;
        if writable && let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let handle = self
            .api
            .grant_file(&self.caller.id, &path.to_string_lossy(), writable);
        Ok(json!({ "file": handle }))
    }

    pub fn end(&self) {
        self.programs.end_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            .map(|e| e["name"].as_str().unwrap())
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
}
