use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use hikari_document::{CommandRefusal, DocumentSession};
use hikari_lua_protocol::{HostService, HostServiceReply, HostServiceRequest};
use hikari_seams::{GlyphOutlinePort, GlyphStyle, TextExtents, TextMeasurePort};

use crate::extents_cache::parse_text_measure_style;
use crate::macro_transaction::{MacroApplyFailure, apply_macro_result, snapshot_for_macro};
use crate::script_host::{LuaScriptHost, RunOutcome, ScriptHostState, ServiceHandler};

const DEFAULT_LOAD_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_RUN_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CACHED_HOSTS: usize = 8;
const MAX_EXTENTS_CACHE_ENTRIES: usize = 16_384;

/// Selects which macro inside a loaded Lua script to execute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MacroSelector<'a> {
    #[default]
    First,
    Index(usize),
    Name(&'a str),
}

/// Summary returned after an automation macro or karaoke template run commits to a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroRunSummary {
    pub macro_name: String,
    pub lines_before: usize,
    pub lines_after: usize,
    pub revision: u64,
    pub generated_fx_lines: usize,
}

/// Errors produced when loading, executing, or committing a Lua automation macro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroRunError {
    InvalidScript(String),
    LoadFailed(String),
    MacroNotFound(String),
    DraftRefused(CommandRefusal),
    Busy,
    Cancelled,
    TimedOut,
    ScriptError(String),
    ApplyFailed(MacroApplyFailure),
}

impl fmt::Display for MacroRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScript(msg) => write!(f, "invalid script: {msg}"),
            Self::LoadFailed(msg) => write!(f, "script load failed: {msg}"),
            Self::MacroNotFound(msg) => write!(f, "macro not found: {msg}"),
            Self::DraftRefused(r) => write!(f, "draft commit refused: {r:?}"),
            Self::Busy => write!(f, "script host is busy"),
            Self::Cancelled => write!(f, "macro run cancelled"),
            Self::TimedOut => write!(f, "macro run timed out"),
            Self::ScriptError(msg) => write!(f, "script error: {msg}"),
            Self::ApplyFailed(err) => write!(f, "apply failed: {err:?}"),
        }
    }
}

impl std::error::Error for MacroRunError {}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

struct CachedHost {
    path: PathBuf,
    stamp: FileStamp,
    host: Arc<LuaScriptHost>,
}

/// Runs Lua automation macros and karaoke templates against a [`DocumentSession`] using cached
/// warm `hikari-lua-helper` processes and host text-measurement / glyph-outline seams.
pub struct AutomationMacroExecutor {
    helper_path: PathBuf,
    shared_include: PathBuf,
    text_measure: Option<Arc<dyn TextMeasurePort>>,
    glyph_outlines: Option<Arc<dyn GlyphOutlinePort>>,
    load_timeout: Duration,
    run_timeout: Duration,
    hosts: Mutex<Vec<CachedHost>>,
}

impl AutomationMacroExecutor {
    pub fn new(helper_path: impl Into<PathBuf>, shared_include: impl Into<PathBuf>) -> Self {
        Self {
            helper_path: helper_path.into(),
            shared_include: shared_include.into(),
            text_measure: None,
            glyph_outlines: None,
            load_timeout: DEFAULT_LOAD_TIMEOUT,
            run_timeout: DEFAULT_RUN_TIMEOUT,
            hosts: Mutex::new(Vec::new()),
        }
    }

    pub fn with_text_measure(mut self, port: Option<Arc<dyn TextMeasurePort>>) -> Self {
        self.text_measure = port.filter(|p| !p.is_noop());
        self
    }

    pub fn with_glyph_outlines(mut self, port: Option<Arc<dyn GlyphOutlinePort>>) -> Self {
        self.glyph_outlines = port.filter(|p| !p.is_noop());
        self
    }

    pub fn with_timeouts(mut self, load_timeout: Duration, run_timeout: Duration) -> Self {
        self.load_timeout = load_timeout;
        self.run_timeout = run_timeout;
        self
    }

    /// Number of warm script hosts currently cached.
    pub fn cached_host_count(&self) -> usize {
        self.hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Terminates and drops all cached helper processes.
    pub fn shutdown(&self) {
        let drained = {
            let mut guard = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *guard)
        };
        for entry in drained {
            entry.host.terminate();
        }
    }

    /// Runs the selected macro in `script` against `session` and commits its edits atomically.
    pub fn run_macro(
        &self,
        script: &Path,
        selector: MacroSelector<'_>,
        session: &mut DocumentSession,
    ) -> Result<MacroRunSummary, MacroRunError> {
        let lines_before = session.document().lines().count();
        let snapshot = snapshot_for_macro(session).map_err(MacroRunError::DraftRefused)?;
        let (canonical_path, host) = self.acquire_host(script)?;

        let info = host.info();
        let (macro_index, macro_name) = resolve_macro(&info.macros, selector)?;

        if !host.run(macro_index as i32, &snapshot, false) {
            let err = host.last_error();
            return if err.is_empty() {
                Err(MacroRunError::Busy)
            } else {
                Err(MacroRunError::ScriptError(err))
            };
        }

        let Some((outcome, message)) = host.wait_finished(self.run_timeout) else {
            host.cancel();
            self.evict_host(&canonical_path, &host);
            host.terminate();
            return Err(MacroRunError::TimedOut);
        };

        match outcome {
            RunOutcome::Ok => {
                let Some(result) = host.last_result() else {
                    return Err(MacroRunError::ScriptError(
                        "macro finished without a result".to_owned(),
                    ));
                };
                apply_macro_result(session, &snapshot, &result, &macro_name, "")
                    .map_err(MacroRunError::ApplyFailed)?;
                let lines_after = session.document().lines().count();
                let generated_fx_lines = session
                    .document()
                    .lines()
                    .filter(|l| !l.comment && l.effect.as_slice() == b"fx")
                    .count();
                Ok(MacroRunSummary {
                    macro_name,
                    lines_before,
                    lines_after,
                    revision: session.revision(),
                    generated_fx_lines,
                })
            }
            RunOutcome::Cancelled | RunOutcome::ForceStopped => {
                if outcome == RunOutcome::ForceStopped {
                    self.evict_host(&canonical_path, &host);
                }
                Err(MacroRunError::Cancelled)
            }
            RunOutcome::HelperLost => {
                self.evict_host(&canonical_path, &host);
                let detail = if message.is_empty() {
                    host.last_error()
                } else {
                    message
                };
                Err(MacroRunError::ScriptError(detail))
            }
            RunOutcome::Failed | RunOutcome::NotValid => {
                let detail = if message.is_empty() {
                    host.last_error()
                } else {
                    message
                };
                Err(MacroRunError::ScriptError(detail))
            }
        }
    }

    /// Runs `templater_script` (`kara-templater`, macro 0) against `session`.
    pub fn apply_karaoke_template(
        &self,
        templater_script: &Path,
        session: &mut DocumentSession,
    ) -> Result<MacroRunSummary, MacroRunError> {
        self.run_macro(templater_script, MacroSelector::First, session)
    }

    fn acquire_host(&self, script: &Path) -> Result<(PathBuf, Arc<LuaScriptHost>), MacroRunError> {
        let meta = fs::metadata(script)
            .map_err(|err| MacroRunError::InvalidScript(format!("{}: {err}", script.display())))?;
        if !meta.is_file() {
            return Err(MacroRunError::InvalidScript(format!(
                "{} is not a regular file",
                script.display()
            )));
        }
        let stamp = FileStamp {
            modified: meta.modified().ok(),
            len: meta.len(),
        };
        let canonical = fs::canonicalize(script).unwrap_or_else(|_| script.to_path_buf());

        let stale = {
            let mut guard = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(pos) = guard.iter().position(|entry| entry.path == canonical) {
                let fresh =
                    guard[pos].stamp == stamp && guard[pos].host.state() == ScriptHostState::Ready;
                if fresh {
                    let entry = guard.remove(pos);
                    let host = Arc::clone(&entry.host);
                    guard.push(entry);
                    return Ok((canonical, host));
                }
                Some(guard.remove(pos).host)
            } else {
                None
            }
        };
        if let Some(old) = stale {
            old.terminate();
        }

        let host = Arc::new(LuaScriptHost::new(
            &self.helper_path,
            canonical.to_string_lossy().into_owned(),
            self.shared_include.to_string_lossy().into_owned(),
            0,
        ));
        host.set_service_handler(Some(measure_service_handler(
            self.text_measure.clone(),
            self.glyph_outlines.clone(),
        )));
        host.load();

        match host.wait_loaded(self.load_timeout) {
            ScriptHostState::Ready => {}
            other => {
                let err = host.last_error();
                host.terminate();
                let detail = if err.is_empty() {
                    format!("{other:?}")
                } else {
                    err
                };
                return Err(MacroRunError::LoadFailed(detail));
            }
        }

        let mut evicted = Vec::new();
        {
            let mut guard = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(pos) = guard.iter().position(|entry| entry.path == canonical) {
                evicted.push(guard.remove(pos).host);
            }
            while guard.len() >= MAX_CACHED_HOSTS {
                evicted.push(guard.remove(0).host);
            }
            guard.push(CachedHost {
                path: canonical.clone(),
                stamp,
                host: Arc::clone(&host),
            });
        }
        for old in evicted {
            old.terminate();
        }
        Ok((canonical, host))
    }

    fn evict_host(&self, canonical: &Path, target: &Arc<LuaScriptHost>) {
        let removed = {
            let mut guard = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
            guard
                .iter()
                .position(|entry| entry.path == canonical && Arc::ptr_eq(&entry.host, target))
                .map(|pos| guard.remove(pos).host)
        };
        if let Some(old) = removed {
            old.terminate();
        }
    }
}

impl Drop for AutomationMacroExecutor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn resolve_macro(
    macros: &[hikari_lua_protocol::ScriptMacro],
    selector: MacroSelector<'_>,
) -> Result<(usize, String), MacroRunError> {
    match selector {
        MacroSelector::First => macros
            .first()
            .map(|m| (0, m.name.clone()))
            .ok_or_else(|| MacroRunError::MacroNotFound("script registers no macros".to_owned())),
        MacroSelector::Index(idx) => macros
            .get(idx)
            .map(|m| (idx, m.name.clone()))
            .ok_or_else(|| MacroRunError::MacroNotFound(format!("macro index {idx} out of range"))),
        MacroSelector::Name(wanted) => macros
            .iter()
            .enumerate()
            .find(|(_, m)| m.name == wanted)
            .map(|(i, m)| (i, m.name.clone()))
            .ok_or_else(|| MacroRunError::MacroNotFound(wanted.to_owned())),
    }
}

/// Answers a script's text measuring and outline requests; the rest are unavailable.
pub fn measure_service_handler(
    text_measure: Option<Arc<dyn TextMeasurePort>>,
    glyph_outlines: Option<Arc<dyn GlyphOutlinePort>>,
) -> ServiceHandler {
    type ExtentsCacheMap = HashMap<(Vec<String>, String), Option<TextExtents>>;
    let cache: Arc<Mutex<ExtentsCacheMap>> = Arc::new(Mutex::new(HashMap::new()));

    Arc::new(
        move |request: HostServiceRequest, reply| match request.service {
            HostService::TextExtents => {
                let Some(port) = text_measure.as_ref() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let text = request.strings.first().map_or("", String::as_str);
                let key = (request.style.clone(), text.to_owned());
                let cached = cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                    .copied();
                let extents = match cached {
                    Some(hit) => hit,
                    None => {
                        let parsed = parse_text_measure_style(&request.style);
                        let measured = port.measure(&parsed, text);
                        let mut map = cache.lock().unwrap_or_else(PoisonError::into_inner);
                        if map.len() >= MAX_EXTENTS_CACHE_ENTRIES {
                            map.clear();
                        }
                        map.insert(key, measured);
                        measured
                    }
                };
                let Some(v) = extents else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = HostServiceReply::ok();
                out.numbers = vec![v.width, v.height, v.descent, v.ext_lead];
                reply(out);
            }
            HostService::TextExtentsMany => {
                let Some(port) = text_measure.as_ref() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let parsed = parse_text_measure_style(&request.style);
                let mut results: Vec<Option<TextExtents>> = vec![None; request.strings.len()];
                let mut missing_indices: Vec<usize> = Vec::new();
                let mut missing_texts: Vec<&str> = Vec::new();
                {
                    let map = cache.lock().unwrap_or_else(PoisonError::into_inner);
                    for (i, text) in request.strings.iter().enumerate() {
                        if let Some(&hit) = map.get(&(request.style.clone(), text.clone())) {
                            results[i] = hit;
                        } else {
                            missing_indices.push(i);
                            missing_texts.push(text.as_str());
                        }
                    }
                }
                if !missing_texts.is_empty() {
                    let mut scratch = Vec::with_capacity(missing_texts.len());
                    port.measure_many(&parsed, &missing_texts, &mut scratch);
                    let mut map = cache.lock().unwrap_or_else(PoisonError::into_inner);
                    if map.len().saturating_add(missing_indices.len()) > MAX_EXTENTS_CACHE_ENTRIES {
                        map.clear();
                    }
                    for (slot, measured) in missing_indices.into_iter().zip(scratch) {
                        results[slot] = measured;
                        map.insert(
                            (request.style.clone(), request.strings[slot].clone()),
                            measured,
                        );
                    }
                }
                let mut out = HostServiceReply::ok();
                for entry in results {
                    out.integers.push(i64::from(entry.is_some()));
                    let e = entry.unwrap_or_default();
                    out.numbers
                        .extend([e.width, e.height, e.descent, e.ext_lead]);
                }
                reply(out);
            }
            HostService::TextOutline => {
                let Some(port) = glyph_outlines.as_ref() else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                if request.style.len() < 5 {
                    reply(HostServiceReply::unavailable());
                    return;
                }
                let parse_f64 =
                    |i: usize| request.style[i].trim_start().parse::<f64>().unwrap_or(0.0);
                let flag = |i: usize| request.integers.get(i).copied().unwrap_or(0) != 0;
                let style = GlyphStyle {
                    family: request.style[0].clone(),
                    size: parse_f64(1),
                    scale_x: parse_f64(2) * 100.0,
                    scale_y: parse_f64(3) * 100.0,
                    spacing: parse_f64(4),
                    bold: flag(0),
                    italic: flag(1),
                    underline: flag(2),
                    strike_out: flag(3),
                };
                let text = request.strings.first().map_or("", String::as_str);
                let Some(outline) = port.outline(&style, text) else {
                    reply(HostServiceReply::unavailable());
                    return;
                };
                let mut out = HostServiceReply::ok();
                out.strings = vec![outline.drawing];
                out.numbers = vec![
                    outline.width,
                    outline.height,
                    outline.ascent,
                    outline.descent,
                ];
                reply(out);
            }
            _ => reply(HostServiceReply::unavailable()),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;

    #[test]
    fn rejects_missing_and_directory_script_paths() {
        let executor = AutomationMacroExecutor::new("/nonexistent/hikari-lua-helper", "");
        let doc = SubtitleDocument::new(load_ass(b"").document);
        let mut session = DocumentSession::new(doc, false);

        let missing = executor.run_macro(
            Path::new("/nonexistent/does_not_exist.lua"),
            MacroSelector::First,
            &mut session,
        );
        assert!(matches!(missing, Err(MacroRunError::InvalidScript(_))));

        let dir_err = executor.run_macro(&std::env::temp_dir(), MacroSelector::First, &mut session);
        assert!(matches!(dir_err, Err(MacroRunError::InvalidScript(_))));
        assert_eq!(executor.cached_host_count(), 0);
    }
}
