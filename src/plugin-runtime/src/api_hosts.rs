use std::path::PathBuf;

use hikari_api::host::{ApiHost, ProgramCall, ProgramHost};
use hikari_api::registry::{Api, ApiResult, Caller, fail, fail_with};
use hikari_plugin_protocol::manifest::Manifest;
use serde_json::{Value, json};

use crate::programs::{
    HandedFile, PluginPrograms, ProgramCaller, ProgramEncoding, ProgramError, ProgramRunRequest,
};

const LINES_A_PAGE: usize = 5_000;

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
        vcs_write: permissions.vcs_write.is_some(),
        hosts: permissions.hosts.is_some(),
        programs: permissions.programs.is_some(),
        presence: permissions.presence.is_some(),
        ..Caller::default()
    }
}

/// The document `caller` reads by default, whole: what an exporter gets.
pub fn document_snapshot(api: &mut Api, host: &mut ApiHost<'_>, caller: &Caller) -> ApiResult {
    let mut read = |operation: &str, params: Value| api.call(host, caller, operation, &params);
    let about = read("documents.get", json!({}))?;
    let mut lines = Vec::new();
    loop {
        let mut page = read(
            "lines.list",
            json!({ "offset": lines.len(), "limit": LINES_A_PAGE }),
        )?;
        let Value::Array(more) = page["lines"].take() else {
            break;
        };
        let last = more.len() < LINES_A_PAGE;
        lines.extend(more);
        if last {
            break;
        }
    }
    let styles = read("styles.list", json!({}))?["styles"].take();
    let info = read("info.list", json!({}))?["info"].take();
    Ok(json!({
        "document": about["document"],
        "revision": about["revision"],
        "title": about["title"],
        "format": about["format"],
        "lines": lines,
        "styles": styles,
        "info": info,
    }))
}
