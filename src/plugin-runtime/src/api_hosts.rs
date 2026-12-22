use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use hikari_api::folder::path_inside;
use hikari_api::host::{ApiHost, DocumentHost, FileHost, ProgramCall, ProgramHost};
use hikari_api::registry::{Api, ApiResult, Caller, fail, fail_with};
use hikari_api::{AppPlaces, Problems};
use hikari_plugin_protocol::manifest::Manifest;
use serde_json::{Value, json};

use crate::programs::{
    HandedFile, PluginPrograms, ProgramCaller, ProgramEncoding, ProgramError, ProgramRunRequest,
};

const PLACE_DATA: &str = "data";

struct DiskFiles<'a> {
    app_places: &'a dyn Fn() -> AppPlaces,
}

impl FileHost for DiskFiles<'_> {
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

    fn app_places(&self) -> AppPlaces {
        (self.app_places)()
    }
}

struct Programs<'a> {
    programs: &'a PluginPrograms,
    run: Option<ProgramRunCall>,
}

/// A `programs.run` that passed every check and waits to run; it blocks until the program ends.
pub struct ProgramRunCall {
    caller: ProgramCaller,
    request: ProgramRunRequest,
}

impl ProgramRunCall {
    pub fn run(self, programs: &PluginPrograms) -> ApiResult {
        match programs.run(&self.caller, &self.request) {
            Ok(out) => Ok(json!({
                "exitCode": out.exit_code,
                "stdout": out.stdout,
                "stderr": out.stderr,
                "encoding": out.encoding.as_str(),
            })),
            Err(err) => program_failure(&err),
        }
    }
}

/// What a plugin's API call came to.
pub enum PluginCallOutcome {
    Done(ApiResult),
    Run(ProgramRunCall),
}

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
        self.run = Some(ProgramRunCall {
            caller: caller_of(caller),
            request: request_of(call),
        });
        Ok(Value::Null)
    }

    fn start(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult {
        match self.programs.start(&caller_of(caller), &request_of(call)) {
            Ok(process) => Ok(json!({ "process": process })),
            Err(err) => program_failure(&err),
        }
    }

    fn send(&mut self, caller: &Caller, process: &str, data: &str, close: bool) -> ApiResult {
        let data = (!data.is_empty()).then_some(data);
        match self.programs.send(&caller_of(caller), process, data, close) {
            Ok(()) => Ok(json!({ "process": process })),
            Err(err) => program_failure(&err),
        }
    }

    fn stop(&mut self, caller: &Caller, process: &str) -> ApiResult {
        match self.programs.stop(&caller_of(caller), process) {
            Ok(()) => Ok(json!({ "process": process })),
            Err(err) => program_failure(&err),
        }
    }
}

/// One plugin's view of the API: its files, the folders it was granted and its programs.
pub struct PluginApiSession {
    api: Api,
    caller: Caller,
    data_dir: PathBuf,
    granted: HashMap<String, (PathBuf, bool)>,
}

/// What a call may reach besides the plugin's own files and programs.
pub struct PluginApiReach<'a> {
    /// Where the plugin can't write, whatever folders it was granted; asked only before a write.
    pub app_places: &'a dyn Fn() -> AppPlaces,
    pub documents: Option<&'a mut dyn DocumentHost>,
    pub problems: Option<&'a mut Problems>,
}

impl PluginApiSession {
    pub fn new(manifest: &Manifest, data_dir: PathBuf) -> Self {
        Self {
            api: Api::new(),
            caller: Caller {
                id: format!("plugin:{}", manifest.id),
                label: manifest.name.clone(),
                programs: manifest.permissions.programs.is_some(),
                ..Caller::default()
            },
            data_dir,
            granted: HashMap::new(),
        }
    }

    pub fn grant(&mut self, permission: &str, folder: &Path, writable: bool) {
        let path = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        self.api
            .grant_folder(&self.caller.id, &path.to_string_lossy(), writable);
        self.granted.insert(permission.to_owned(), (path, writable));
    }

    /// Makes a call, except for running a program to its end, which the caller does off the UI thread.
    pub fn call(
        &mut self,
        programs: &PluginPrograms,
        reach: PluginApiReach<'_>,
        operation: &str,
        params: &Value,
    ) -> PluginCallOutcome {
        let mut files = DiskFiles {
            app_places: reach.app_places,
        };
        let mut programs = Programs {
            programs,
            run: None,
        };
        let mut host = ApiHost {
            files: Some(&mut files),
            programs: Some(&mut programs),
            documents: reach.documents.map(|d| d as &mut dyn DocumentHost),
            problems: reach.problems,
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, &self.caller, operation, params);
        match programs.run {
            Some(run) => PluginCallOutcome::Run(run),
            None => PluginCallOutcome::Done(result),
        }
    }

    /// Answers `files.open` for the plugin's data folder or a granted folder, without a dialog.
    pub fn open(&mut self, params: &Value) -> Result<Value, String> {
        let place = params.get("place").and_then(Value::as_str).unwrap_or("");
        let rel = params.get("path").and_then(Value::as_str).unwrap_or("");
        let (root, writable) = if place == PLACE_DATA {
            fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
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
}
