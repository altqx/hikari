use std::path::Path;

use hikari_base64::decode as b64_decode;
use serde_json::{Value, json};

use crate::guarded_places::{AppPlaces, holds_guarded_place};
use crate::host::{ApiHost, FileHost, ProgramCall, ProgramFile, ProgramHost};
use crate::registry::{Api, ApiError, ApiResult, Caller, err, errors};

const DEFAULT_TIMEOUT_MS: i32 = 60_000;

fn programs_for<'h>(
    host: &'h mut ApiHost<'_>,
    caller: &Caller,
) -> Result<&'h mut dyn ProgramHost, Box<ApiError>> {
    if !caller.is_plugin() || !caller.programs {
        return Err(err(
            errors::NOT_GRANTED,
            "Only a plugin whose manifest asks for programs may run them.",
        ));
    }
    match host.programs.as_deref_mut() {
        Some(programs) => Ok(programs),
        None => Err(err(errors::UNAVAILABLE, "Programs can't run here.")),
    }
}

fn granted_files(
    api: &Api,
    caller: &Caller,
    params: &Value,
    places: &AppPlaces,
) -> Result<Vec<ProgramFile>, Box<ApiError>> {
    let grants = api.caller_grants(&caller.id);
    let handles = params["files"].as_array().into_iter().flatten();
    handles
        .enumerate()
        .map(|(i, handle)| {
            let handle = handle.as_str().unwrap_or("");
            let file = grants
                .and_then(|held| held.find_file(handle))
                .map(|file| (&file.path, file.writable));
            let folder = || {
                grants
                    .and_then(|held| held.find_folder(handle))
                    .map(|folder| {
                        let path = Path::new(&folder.path);
                        let writable = folder.writable && !holds_guarded_place(path, places);
                        (&folder.path, writable)
                    })
            };
            file.or_else(folder)
                .map(|(path, writable)| ProgramFile {
                    path: path.clone(),
                    writable,
                })
                .ok_or_else(|| {
                    Box::new(ApiError::with_data(
                        errors::NOT_GRANTED,
                        format!("The plugin doesn't hold {handle}."),
                        json!({ "pointer": format!("/files/{i}") }),
                    ))
                })
        })
        .collect()
}

fn app_places(host: &ApiHost<'_>) -> AppPlaces {
    host.files
        .as_deref()
        .map(FileHost::app_places)
        .unwrap_or_default()
}

fn program_call(
    api: &Api,
    caller: &Caller,
    params: &Value,
    places: &AppPlaces,
) -> Result<ProgramCall, Box<ApiError>> {
    Ok(ProgramCall {
        program: params["program"].as_str().unwrap_or("").to_owned(),
        args: params["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        files: granted_files(api, caller, params, places)?,
        input: Vec::new(),
        base64: params["encoding"] == "base64",
        timeout_ms: params["timeout"]
            .as_i64()
            .map_or(DEFAULT_TIMEOUT_MS, |timeout| timeout as i32),
    })
}

fn stdin_bytes(params: &Value, base64: bool) -> Result<Vec<u8>, Box<ApiError>> {
    let text = params["stdin"].as_str().unwrap_or("").as_bytes();
    if !base64 {
        return Ok(text.to_vec());
    }
    b64_decode(text).ok_or_else(|| {
        Box::new(ApiError::with_data(
            errors::INVALID_PARAMS,
            "stdin isn't base64.",
            json!({ "pointer": "/stdin" }),
        ))
    })
}

pub(crate) fn op_programs_run(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let places = app_places(host);
    let programs = programs_for(host, caller)?;
    let mut call = program_call(api, caller, params, &places)?;
    call.input = stdin_bytes(params, call.base64)?;
    programs.run(caller, call)
}

pub(crate) fn op_programs_start(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let places = app_places(host);
    let programs = programs_for(host, caller)?;
    programs.start(caller, program_call(api, caller, params, &places)?)
}

pub(crate) fn op_programs_send(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    programs_for(host, caller)?.send(
        caller,
        params["process"].as_str().unwrap_or(""),
        params["data"].as_str().unwrap_or(""),
        params["close"].as_bool().unwrap_or(false),
    )
}

pub(crate) fn op_programs_stop(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    programs_for(host, caller)?.stop(caller, params["process"].as_str().unwrap_or(""))
}
