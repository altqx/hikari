use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use hikari_api::AppPlaces;
use hikari_api::folder::path_inside;
use hikari_api::host::{ApiHost, FileHost, ProgramCall, ProgramHost};
use hikari_api::registry::{Api, ApiResult, Caller, fail, fail_with};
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

/// Answers a plugin's `programs.*` calls. What starts a program is only checked and kept in
/// `waiting`, because setting up its sandbox takes too long for the UI thread.
pub struct ProgramsPort<'a> {
    programs: &'a PluginPrograms,
    pub waiting: Option<WaitingProgram>,
}

impl<'a> ProgramsPort<'a> {
    pub fn new(programs: &'a PluginPrograms) -> Self {
        Self {
            programs,
            waiting: None,
        }
    }

    fn wait(&mut self, caller: &Caller, call: ProgramCall, keeps_running: bool) -> ApiResult {
        self.waiting = Some(WaitingProgram {
            caller: caller_of(caller),
            request: request_of(call),
            keeps_running,
        });
        Ok(Value::Null)
    }
}

/// A `programs.run` or `programs.start` that passed every check and waits for its program.
pub struct WaitingProgram {
    caller: ProgramCaller,
    request: ProgramRunRequest,
    keeps_running: bool,
}

impl WaitingProgram {
    /// Starts the program, and waits for its end if it was called with `programs.run`.
    pub fn answer(self, programs: &PluginPrograms) -> ApiResult {
        if self.keeps_running {
            return match programs.start(&self.caller, &self.request) {
                Ok(process) => Ok(json!({ "process": process })),
                Err(err) => program_failure(&err),
            };
        }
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

impl ProgramHost for ProgramsPort<'_> {
    fn run(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult {
        self.wait(caller, call, false)
    }

    fn start(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult {
        self.wait(caller, call, true)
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

/// Who a plugin is to the API: what its manifest was granted, and nothing the user reviews.
pub fn plugin_caller(manifest: &Manifest) -> Caller {
    let permissions = &manifest.permissions;
    Caller {
        id: format!("plugin:{}", manifest.id),
        label: manifest.name.clone(),
        all_documents: permissions.all_documents.is_some(),
        vcs_read: permissions.vcs_read.is_some(),
        programs: permissions.programs.is_some(),
        presence: permissions.presence.is_some(),
        ..Caller::default()
    }
}

/// Finds the file a `files.open` call names in the plugin's data folder or a granted folder, and
/// whether the plugin may write it.
pub fn file_in_place(
    data_dir: &Path,
    granted: impl Fn(&str) -> Option<(PathBuf, bool)>,
    params: &Value,
) -> Result<(PathBuf, bool), String> {
    let place = params.get("place").and_then(Value::as_str).unwrap_or("");
    let rel = params.get("path").and_then(Value::as_str).unwrap_or("");
    let (root, writable) = if place == PLACE_DATA {
        fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        (data_dir.to_path_buf(), true)
    } else {
        granted(place).ok_or_else(|| format!("no folder is granted for “{place}”"))?
    };
    let path = path_inside(&root, rel)?;
    if writable && let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    Ok((path, writable))
}

/// One plugin's view of the API outside the app: its files, the folders it was granted and its programs.
pub struct PluginApiSession {
    api: Api,
    caller: Caller,
    data_dir: PathBuf,
    granted: HashMap<String, (PathBuf, bool)>,
}

impl PluginApiSession {
    pub fn new(manifest: &Manifest, data_dir: PathBuf) -> Self {
        Self {
            api: Api::new(),
            caller: plugin_caller(manifest),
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

    /// Makes a call and waits for its answer. `app_places` is where the plugin can't write,
    /// whatever folders it was granted.
    pub fn call(
        &mut self,
        programs: &PluginPrograms,
        app_places: &dyn Fn() -> AppPlaces,
        operation: &str,
        params: &Value,
    ) -> ApiResult {
        let mut files = DiskFiles { app_places };
        let mut port = ProgramsPort::new(programs);
        let mut host = ApiHost {
            files: Some(&mut files),
            programs: Some(&mut port),
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, &self.caller, operation, params);
        match port.waiting {
            Some(program) => program.answer(programs),
            None => result,
        }
    }

    /// Answers `files.open` for the plugin's data folder or a granted folder, without a dialog.
    pub fn open(&mut self, params: &Value) -> Result<Value, String> {
        let granted = |place: &str| self.granted.get(place).cloned();
        let (path, writable) = file_in_place(&self.data_dir, granted, params)?;
        let handle = self
            .api
            .grant_file(&self.caller.id, &path.to_string_lossy(), writable);
        Ok(json!({ "file": handle }))
    }
}
