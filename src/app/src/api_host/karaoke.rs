use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ai_ui::review::AiReviewHub;
use hikari_api::{
    AlignHost, AlignRequest, AlignResult, HssTemplateEvalOutcome, HssTemplateEvalRequest,
    HssTemplateHost, HssTemplatePreviewOutcome, KaraokeHost, KaraokeTemplaterHost,
    TemplatePreviewOutcome,
};
use hikari_audio_core::{
    DisplayAudio, Hyphenation, KaraokeCharClass, ReadingAnalyzer, ReadingWord,
};
use hikari_automation::{BUILTIN_KARAOKE_TEMPLATER, SharedLuaTrust, script_file_name};
use hikari_automation_ui::AutomationRuntimeHandle;
use hikari_document::DocumentId;
use hikari_hss::{
    HssId, IncludeError, IncludeResolver, MAX_INCLUDED_FILES, is_absolute_path, parse_hss,
};
use hikari_hss_generate::{DEFAULT_LUA_TIMEOUT, LuaPermission, Stop};
use hikari_lua_protocol::{MacroSnapshot, ScriptState};
use hikari_seams::MorphAnalyzer;
use hikari_shell::{WorkspaceHandle, active_settings_window};
use sha1_smol::Sha1;

use super::ports::AppCell;
use super::slow::{Done, HssEvalKey, HssTemplateEvalItem, PreloadedIncludes, SlowWork, Wanted};
use crate::line_generators::{LineGenerators, SavedFileGenerators};

type Readings = Box<dyn Fn(&[u16]) -> Vec<ReadingWord>>;

pub(super) struct TemplaterPort<'a> {
    script: Option<String>,
    slow: &'a RefCell<SlowWork>,
}

impl KaraokeTemplaterHost for TemplaterPort<'_> {
    fn available(&self) -> bool {
        self.script.is_some()
    }

    fn preview(&mut self, snapshot: &MacroSnapshot) -> TemplatePreviewOutcome {
        let Some(script) = self.script.clone() else {
            return TemplatePreviewOutcome {
                result: None,
                error: "No karaoke templater is loaded.".to_owned(),
            };
        };
        let wanted = Wanted::KaraokeTemplatePreview {
            script,
            snapshot: Box::new(snapshot.clone()),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::KaraokeTemplatePreview(outcome)) => outcome,
            _ => TemplatePreviewOutcome {
                result: None,
                error: "Template preview is waiting for the templater.".to_owned(),
            },
        }
    }
}

pub(super) struct KaraokePort<'a> {
    readings: Option<Readings>,
    audio: Option<Arc<DisplayAudio>>,
    lua_trust: SharedLuaTrust,
    templater: TemplaterPort<'a>,
    slow: &'a RefCell<SlowWork>,
}

impl<'a> KaraokePort<'a> {
    pub(super) fn new(
        analyzer: Option<Arc<dyn MorphAnalyzer>>,
        audio: Option<Arc<DisplayAudio>>,
        lua_trust: SharedLuaTrust,
        templater_script: Option<String>,
        slow: &'a RefCell<SlowWork>,
    ) -> Self {
        Self {
            readings: analyzer.map(|analyzer| {
                Box::new(move |text: &[u16]| words(analyzer.as_ref(), text)) as Readings
            }),
            audio,
            lua_trust,
            templater: TemplaterPort {
                script: templater_script,
                slow,
            },
            slow,
        }
    }
}

pub(super) fn loaded_templater_script(cx: &gpui::App) -> Option<String> {
    let runtime = cx.try_global::<AutomationRuntimeHandle>()?;
    let runtime = runtime.0.read(cx);
    let wanted = script_file_name(BUILTIN_KARAOKE_TEMPLATER);
    runtime
        .scripts()
        .iter()
        .find(|s| {
            matches!(s.state, ScriptState::Ready | ScriptState::Running)
                && script_file_name(&s.path) == wanted
        })
        .map(|s| s.path.clone())
}

fn words(analyzer: &dyn MorphAnalyzer, text: &[u16]) -> Vec<ReadingWord> {
    let mut tokens = Vec::new();
    analyzer.tokenize(&String::from_utf16_lossy(text), &mut tokens);
    tokens
        .into_iter()
        .map(|token| ReadingWord {
            surface: token.surface.encode_utf16().collect(),
            reading: token.reading.encode_utf16().collect(),
        })
        .collect()
}

impl KaraokeHost for KaraokePort<'_> {
    fn classes(&self) -> KaraokeCharClass {
        KaraokeCharClass::unicode()
    }

    fn hyphenation(&self) -> Option<&Hyphenation> {
        Some(Hyphenation::english())
    }

    fn readings(&self) -> Option<ReadingAnalyzer<'_>> {
        self.readings
            .as_ref()
            .map(|readings| readings.as_ref() as ReadingAnalyzer<'_>)
    }

    fn onsets(&mut self) -> Option<Vec<i32>> {
        let audio = self
            .audio
            .clone()
            .filter(|audio| audio.finished() && audio.sample_rate() > 0)?;
        match self.slow.borrow_mut().ask(Wanted::Onsets(audio))? {
            Done::Onsets(onsets) => onsets,
            _ => None,
        }
    }

    fn templater(&mut self) -> Option<&mut dyn KaraokeTemplaterHost> {
        self.templater
            .available()
            .then_some(&mut self.templater as &mut dyn KaraokeTemplaterHost)
    }

    fn lua_trust(&self) -> SharedLuaTrust {
        self.lua_trust.clone()
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        let wanted = Wanted::Align {
            request: request.clone(),
            audio: self.audio.clone(),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Align(result)) => result,
            _ => AlignResult::default(),
        }
    }
}

fn resolve_rel(base_file: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = match base_file.rsplit_once(['/', '\\']) {
        Some((dir, _)) if !dir.is_empty() => dir.split(['/', '\\']).collect(),
        _ => Vec::new(),
    };
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn preload_includes(
    source: &[u8],
    file_path: Option<&Path>,
    resolver: &dyn IncludeResolver,
) -> PreloadedIncludes {
    let mut files: HashMap<String, Result<Vec<u8>, IncludeError>> = HashMap::new();
    let root_name = file_path
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .unwrap_or("untitled.hss")
        .to_owned();
    let parsed = parse_hss(source);
    let mut queue: VecDeque<(String, String, bool)> = VecDeque::new();
    for inc in &parsed.document.header.includes {
        queue.push_back((root_name.clone(), inc.path.clone(), true));
    }
    for asset in parsed
        .document
        .header
        .font_files
        .iter()
        .chain(&parsed.document.header.graphic_files)
    {
        queue.push_back((root_name.clone(), asset.path.clone(), false));
    }
    while let Some((current, raw_rel, recurse)) = queue.pop_front() {
        if raw_rel.contains('\0') || is_absolute_path(&raw_rel) || files.len() >= MAX_INCLUDED_FILES
        {
            continue;
        }
        let target = resolve_rel(&current, &raw_rel);
        if files.contains_key(&target) {
            continue;
        }
        let res = resolver.load(&target);
        if recurse && let Ok(bytes) = &res {
            let nested = parse_hss(bytes);
            for inc in &nested.document.header.includes {
                queue.push_back((target.clone(), inc.path.clone(), true));
            }
        }
        files.insert(target, res);
    }
    PreloadedIncludes {
        files: Arc::new(files),
    }
}

fn hss_eval_digest(
    file_path: &Path,
    source: &[u8],
    includes: &PreloadedIncludes,
    block_id: Option<&HssId>,
) -> [u8; 20] {
    let mut sha = Sha1::new();
    sha.update(file_path.to_string_lossy().as_bytes());
    sha.update(&[0]);
    sha.update(source);
    sha.update(&[0]);
    let mut keys: Vec<&String> = includes.files.keys().collect();
    keys.sort();
    for key in keys {
        sha.update(key.as_bytes());
        sha.update(&[0]);
        if let Some(Ok(bytes)) = includes.files.get(key) {
            sha.update(bytes);
        }
        sha.update(&[0]);
    }
    if let Some(bid) = block_id {
        sha.update(bid.as_str().as_bytes());
    }
    sha.digest().bytes()
}

pub(super) fn lua_permission_can_run(permission: &LuaPermission) -> bool {
    match permission {
        LuaPermission::Allowed => true,
        LuaPermission::Only(codes) => !codes.is_empty(),
        LuaPermission::Denied => false,
    }
}

pub(super) struct HssTemplatePort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl HssTemplatePort<'_, '_> {
    fn trusted_generators(
        &self,
        document: Option<DocumentId>,
        source: &[u8],
        file_path: Option<&Path>,
    ) -> Option<LineGenerators> {
        self.cx.read(|cx| {
            let mut gens = if let Some(id) = document {
                if let (Some(hub), Some(ws)) = (
                    AiReviewHub::global(cx),
                    cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)),
                ) && let Some(session) = ws.session(id, cx)
                    && hub.read(cx).controller().waiting(id, session) > 0
                {
                    return None;
                }
                LineGenerators::of(id, cx)
            } else {
                let path = file_path?;
                let window = active_settings_window(cx);
                let saved = SavedFileGenerators::for_app(window, Stop::default(), cx);
                saved.with_own_fonts(path, source, Vec::new(), None)
            };
            if !lua_permission_can_run(&gens.inputs.lua) {
                return None;
            }
            gens.inputs.lua_timeout = Some(DEFAULT_LUA_TIMEOUT);
            Some(gens)
        })
    }
}

impl HssTemplateHost for HssTemplatePort<'_, '_> {
    fn evaluate_templates(
        &mut self,
        request: HssTemplateEvalRequest<'_>,
    ) -> Option<HssTemplateEvalOutcome> {
        let Some(generators) =
            self.trusted_generators(request.document, request.source, request.file_path)
        else {
            return Some(HssTemplateEvalOutcome::Untrusted);
        };
        let includes = preload_includes(request.source, request.file_path, request.resolver);
        let file_path = request
            .file_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("untitled.hss"));
        let key = HssEvalKey {
            file_path: file_path.clone(),
            digest: hss_eval_digest(&file_path, request.source, &includes, None),
            block_id: None,
        };
        let wanted = Wanted::HssTemplateEval {
            key,
            payload: Some(Box::new(HssTemplateEvalItem {
                source: request.source.to_vec(),
                file_path,
                includes,
                generators,
            })),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::HssTemplateEval(outcome)) => Some(outcome),
            _ => None,
        }
    }

    fn evaluate_templates_batch(
        &mut self,
        requests: &[HssTemplateEvalRequest<'_>],
    ) -> Option<Vec<HssTemplateEvalOutcome>> {
        let mut keys = Vec::with_capacity(requests.len());
        let mut items = Vec::with_capacity(requests.len());
        let mut any_trusted = false;
        for req in requests {
            let file_path = req
                .file_path
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("untitled.hss"));
            if let Some(generators) =
                self.trusted_generators(req.document, req.source, req.file_path)
            {
                let includes = preload_includes(req.source, req.file_path, req.resolver);
                let digest = hss_eval_digest(&file_path, req.source, &includes, None);
                keys.push(HssEvalKey {
                    file_path: file_path.clone(),
                    digest,
                    block_id: None,
                });
                items.push(Some(HssTemplateEvalItem {
                    source: req.source.to_vec(),
                    file_path,
                    includes,
                    generators,
                }));
                any_trusted = true;
            } else {
                keys.push(HssEvalKey {
                    file_path,
                    digest: [0u8; 20],
                    block_id: None,
                });
                items.push(None);
            }
        }
        if !any_trusted {
            return Some(vec![HssTemplateEvalOutcome::Untrusted; requests.len()]);
        }
        let wanted = Wanted::HssTemplateEvalBatch {
            keys,
            payload: Some(items),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::HssTemplateEvalBatch(outcomes)) => Some(outcomes),
            _ => None,
        }
    }

    fn preview_karaoke_line(
        &mut self,
        document: DocumentId,
        source: &[u8],
        file_path: Option<&Path>,
        _project_root: Option<&Path>,
        resolver: &dyn IncludeResolver,
        block_id: Option<&HssId>,
    ) -> Option<HssTemplatePreviewOutcome> {
        let Some(generators) = self.trusted_generators(Some(document), source, file_path) else {
            return Some(HssTemplatePreviewOutcome::Untrusted);
        };
        let includes = preload_includes(source, file_path, resolver);
        let file_path = file_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("untitled.hss"));
        let key = HssEvalKey {
            file_path: file_path.clone(),
            digest: hss_eval_digest(&file_path, source, &includes, block_id),
            block_id: block_id.cloned(),
        };
        let wanted = Wanted::HssKaraokePreview {
            key,
            payload: Some(Box::new((
                HssTemplateEvalItem {
                    source: source.to_vec(),
                    file_path,
                    includes,
                    generators,
                },
                block_id.cloned(),
            ))),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::HssKaraokePreview(outcome)) => Some(outcome),
            _ => None,
        }
    }
}

pub(super) struct AlignPort<'a> {
    audio: Option<Arc<DisplayAudio>>,
    slow: &'a RefCell<SlowWork>,
}

impl<'a> AlignPort<'a> {
    pub(super) fn new(audio: Option<Arc<DisplayAudio>>, slow: &'a RefCell<SlowWork>) -> Self {
        Self { audio, slow }
    }
}

impl AlignHost for AlignPort<'_> {
    fn available_programs(&self) -> Vec<String> {
        let mut found = Vec::new();
        for name in ["whisperx", "mfa"] {
            if hikari_agent_catalog::program_on_path(name).is_some() {
                found.push(name.to_owned());
            }
        }
        found
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        let wanted = Wanted::Align {
            request: request.clone(),
            audio: self.audio.clone(),
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Align(result)) => result,
            _ => AlignResult::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn lua_permission_gate_rejects_denied_and_empty_remembered_sets() {
        assert!(!lua_permission_can_run(&LuaPermission::Denied));
        assert!(!lua_permission_can_run(&LuaPermission::Only(Arc::new(
            BTreeSet::new()
        ))));
        assert!(lua_permission_can_run(&LuaPermission::Allowed));
        let mut codes = BTreeSet::new();
        codes.insert(hikari_hss_generate::LuaCodeId::of(
            [b"return {}".as_slice()],
        ));
        assert!(lua_permission_can_run(&LuaPermission::Only(Arc::new(
            codes
        ))));
    }
}
