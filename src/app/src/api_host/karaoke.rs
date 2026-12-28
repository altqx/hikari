use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
use hikari_hss_generate::{LuaPermission, Stop};
use hikari_lua_protocol::{MacroSnapshot, ScriptState};
use hikari_seams::MorphAnalyzer;
use hikari_shell::{active_settings_window, document_project};

use super::ports::AppCell;
use super::slow::{Done, PreloadedIncludes, SlowWork, Wanted};
use crate::line_generators::{LineGenerators, SavedFileGenerators};
use crate::projects::{TrustedFolders, real_folder};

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
        project_root: Option<&Path>,
    ) -> Option<LineGenerators> {
        self.cx.read(|cx| {
            let window = active_settings_window(cx);
            let saved = SavedFileGenerators::for_app(window, Stop::default(), cx);
            let trusted_folders = TrustedFolders::of(cx);
            let is_trusted = file_path.is_some_and(|p| saved.trusts(p))
                || project_root.is_some_and(|r| trusted_folders.hold(&real_folder(r)))
                || document
                    .and_then(|id| document_project(id, cx))
                    .is_some_and(|p| p.trusted);
            if !is_trusted {
                return None;
            }
            let mut gens = if let Some(id) = document {
                LineGenerators::of(id, cx)
            } else {
                let path = file_path.unwrap_or_else(|| Path::new("untitled.hss"));
                saved.with_own_fonts(path, source, Vec::new(), None)
            };
            gens.inputs.lua = LuaPermission::Allowed;
            Some(gens)
        })
    }
}

impl HssTemplateHost for HssTemplatePort<'_, '_> {
    fn evaluate_templates(
        &mut self,
        request: HssTemplateEvalRequest<'_>,
    ) -> Option<HssTemplateEvalOutcome> {
        let Some(generators) = self.trusted_generators(
            request.document,
            request.source,
            request.file_path,
            request.project_root,
        ) else {
            return Some(HssTemplateEvalOutcome::Untrusted);
        };
        let includes = preload_includes(request.source, request.file_path, request.resolver);
        let file_path = request
            .file_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("untitled.hss"));
        let wanted = Wanted::HssTemplateEval {
            source: request.source.to_vec(),
            file_path,
            includes,
            generators,
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::HssTemplateEval(outcome)) => Some(outcome),
            _ => None,
        }
    }

    fn preview_karaoke_line(
        &mut self,
        document: DocumentId,
        source: &[u8],
        file_path: Option<&Path>,
        project_root: Option<&Path>,
        resolver: &dyn IncludeResolver,
        block_id: Option<&HssId>,
    ) -> Option<HssTemplatePreviewOutcome> {
        let Some(generators) =
            self.trusted_generators(Some(document), source, file_path, project_root)
        else {
            return Some(HssTemplatePreviewOutcome::Untrusted);
        };
        let includes = preload_includes(source, file_path, resolver);
        let file_path = file_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("untitled.hss"));
        let wanted = Wanted::HssKaraokePreview {
            source: source.to_vec(),
            file_path,
            includes,
            generators,
            block_id: block_id.cloned(),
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
