#![forbid(unsafe_code)]

mod check;
mod fonts;
mod live;
mod problem;
mod semantic;
mod source_lines;
mod syntax_hint;
mod tries;

pub use check::{
    CheckDiagnostic, CheckReport, CheckSeverity, check_source, check_source_with_resolver,
};
pub use fonts::own_fonts;
pub use hikari_export as export;
pub use live::LiveLines;
pub use problem::{CompileFailure, Problem, ProblemKind};
pub use semantic::{SemanticWarning, SemanticWarningKind};
pub use syntax_hint::{
    SyntaxHintContext, describe_problem_with_hint, source_excerpt, syntax_error_hint,
};
pub use tries::{Reroll, TriedLines, lines_alone, lines_of_source};

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_export::{ExportFormat, ExportLineNote, ExportOptions, TextLayout, export_document};
use hikari_hss::{
    CompileOptions, CompiledAss, GeneratorFailure, GeneratorProvider, HssBlock, HssDiagnostic,
    HssDiagnosticKind, HssDocument, HssSeverity, IncludeError, IncludeResolver, LiveBlocks,
    NoopGeneratorProvider, StyleBlock, TextDirection, compile_to_ass, parse_hss, source_folder,
};
use hikari_hss_generate::{CacheSetup, FinishedLines, read_back};
use hikari_hss_session::{AddedFile, FsIncludeResolver, HssBinding, HssSave, NameOnDisk};
use hikari_subtitle::SavePlace;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Ass {
        include_sources: bool,
        embed_fonts: bool,
    },
    Export(ExportFormat),
}

/// One `.hss` file to compile, and what to leave out of the result.
pub struct CompileJob<'a> {
    pub file: &'a Path,
    /// The folder that includes and fonts can't leave. The file's own folder when `None`.
    pub project: Option<&'a Path>,
    /// Where the result goes. Paths written in an ASS are relative to its folder.
    pub output: &'a Path,
    pub target: Target,
    pub forced_only: bool,
    pub no_sdh: bool,
    pub app_version: &'a str,
    pub export: ExportOptions,
    pub generators: &'a dyn GeneratorProvider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compiled {
    pub bytes: Vec<u8>,
    pub warnings: Vec<Problem>,
    pub semantic_warnings: Vec<SemanticWarning>,
    pub notes: Vec<ExportLineNote>,
    /// The files that the job's file is made of besides itself: its includes, fonts and graphics.
    pub parts: Vec<PathBuf>,
}

/// Compiles a file from disk without writing anything.
pub fn compile_file(job: &CompileJob<'_>) -> Result<Compiled, CompileFailure> {
    let source =
        std::fs::read(job.file).map_err(|error| CompileFailure::Unreadable(error.kind()))?;
    compile_source(job, &source, &[])
}

/// Result of compiling `.hss` source bytes with an explicit include resolver.
pub struct ConfinedCompiled {
    pub ass: CompiledAss,
    pub language: Option<String>,
    pub text_layouts: std::collections::BTreeMap<Vec<u8>, TextLayout>,
    pub warnings: Vec<Problem>,
    pub semantic_warnings: Vec<SemanticWarning>,
}

fn is_compiler_warning(diag: &HssDiagnostic) -> bool {
    diag.severity == HssSeverity::Warning
        || matches!(
            diag.kind,
            HssDiagnosticKind::UnknownField { .. }
                | HssDiagnosticKind::UnknownFlag { .. }
                | HssDiagnosticKind::IncludeChaptersDropped { .. }
        )
}

/// Compiles `.hss` source bytes into ASS using an explicit include resolver and no external generators.
pub fn compile_source_with_resolver(
    source: &[u8],
    file: &Path,
    output: &Path,
    resolver: Option<&dyn IncludeResolver>,
    forced_only: bool,
    no_sdh: bool,
    app_version: &str,
) -> Result<ConfinedCompiled, CompileFailure> {
    let parsed = parse_hss(source);
    let (errors, mut warnings): (Vec<_>, Vec<_>) = parsed
        .diagnostics
        .into_iter()
        .partition(|d| d.severity == HssSeverity::Error);
    if !errors.is_empty() || parsed.document.is_read_only() {
        let reasons = parsed.document.read_only;
        return Err(CompileFailure::Refused {
            problems: errors
                .into_iter()
                .map(|d| Problem::in_file(file, source, d))
                .collect(),
            reasons,
        });
    }
    warnings.retain(is_compiler_warning);
    let source_dir = source_folder(file, output);
    let options = CompileOptions {
        forced_only,
        no_sdh,
        app_version,
        root_path: file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
        source_folder: &source_dir,
        ..CompileOptions::default()
    };
    let mut ass = compile_to_ass(&parsed.document, resolver, &NoopGeneratorProvider, &options)
        .map_err(|error| Problem::of_compile_error(file, source, error, &[], None))
        .map_err(|problem| CompileFailure::Refused {
            problems: vec![problem],
            reasons: Vec::new(),
        })?;
    let mut problems: Vec<Problem> = warnings
        .into_iter()
        .chain(std::mem::take(&mut ass.diagnostics))
        .map(|d| Problem::in_file(file, source, d))
        .collect();
    problems.dedup();
    let semantic_warnings =
        semantic::collect_warnings(file, source, &parsed.document, &ass.styles, &[], resolver);
    let layouts = text_layouts(&ass.styles);
    Ok(ConfinedCompiled {
        ass,
        language: parsed.document.header.language,
        text_layouts: layouts,
        warnings: problems,
        semantic_warnings,
    })
}

/// Loads compiled ASS bytes, remaps LineIds back to `document`'s `.hss` lines, and translates an optional line filter.
pub fn document_for_export(
    compiled: &ConfinedCompiled,
    document: &SubtitleDocument,
    chosen_lines: Option<&std::collections::BTreeSet<hikari_subtitle::LineId>>,
) -> (
    SubtitleDocument,
    Option<std::collections::BTreeSet<hikari_subtitle::LineId>>,
) {
    let mut parts = load_ass(&compiled.ass.ass_bytes).document;
    let mapped = source_lines::take_ids(&mut parts, &compiled.ass.sources, document);
    let lines = chosen_lines.map(|chosen| mapped.of(chosen));
    (SubtitleDocument::new(parts), lines)
}

/// Compiles an open `.hss` as it is now, saved or not. `job.file` is where it is saved, or would be.
pub fn compile_document(
    document: &SubtitleDocument,
    job: &CompileJob<'_>,
) -> Result<Compiled, CompileFailure> {
    let save = saved_as(document, job.file)?;
    compile_source(job, &save.bytes, &save.added_files)
}

/// What the generated Lines of a file depend on in its video.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VideoNeeds {
    pub fonts: bool,
    pub frame_times: bool,
}

/// `source` holds the bytes of `file`.
pub fn needs_of_video(file: &Path, project: Option<&Path>, source: &[u8]) -> VideoNeeds {
    let files = SourceFiles::new(file, project, &[]);
    let document = parse_hss(source).document;
    let blocks = LiveBlocks::new(document, Some(&files), &CompileOptions::default());
    let Ok(blocks) = blocks else {
        return VideoNeeds::default();
    };
    let file = blocks.file();
    let makes_lines = |block: &HssBlock| {
        use HssBlock::{Effect, Graph, Motion, Template};
        matches!(block, Template(_) | Graph(_) | Effect(_) | Motion(_))
    };
    VideoNeeds {
        fonts: file.blocks.iter().any(makes_lines),
        frame_times: hikari_hss_generate::reads_frame_times(&file),
    }
}

fn saved_as(document: &SubtitleDocument, file: &Path) -> Result<HssSave, CompileFailure> {
    let binding = HssBinding::of(document).ok_or(CompileFailure::NotHss)?;
    let place = SavePlace {
        file,
        ..SavePlace::default()
    };
    binding
        .encode_at(document, place, &|_, _| NameOnDisk::Free)
        .map_err(CompileFailure::NotSaveable)
}

/// What an export of an open `.hss` starts from.
pub struct ExportSource {
    /// The compiled ASS. A Line that comes from a Line of the `.hss` has that Line's id.
    pub document: SubtitleDocument,
    /// The job's options, with the chosen Lines and what only the `.hss` knows about its styles.
    pub options: ExportOptions,
    pub warnings: Vec<Problem>,
}

/// Compiles an open `.hss` as it is now to the ASS that export steps and exporters take.
/// `job.export.lines` chooses among the Lines of `document`.
pub fn export_source(
    document: &SubtitleDocument,
    job: &CompileJob<'_>,
) -> Result<ExportSource, CompileFailure> {
    let save = saved_as(document, job.file)?;
    let made = compile_ass(job, &save.bytes, &save.added_files)?;
    let mut options = made.export_options(&job.export);
    let mut parts = load_ass(&made.ass.ass_bytes).document;
    let lines = source_lines::take_ids(&mut parts, &made.ass.sources, document);
    options.lines = (job.export.lines.as_ref()).map(|chosen| lines.of(chosen));
    Ok(ExportSource {
        document: SubtitleDocument::new(parts),
        options,
        warnings: made.warnings,
    })
}

/// The generated Lines of `ass`, when it was compiled from what `document` is now. `file` and
/// `project` are as in [`CompileJob`].
pub fn finished_lines(
    document: &SubtitleDocument,
    file: &Path,
    project: Option<&Path>,
    setup: CacheSetup<'_>,
    ass: &[u8],
) -> Option<FinishedLines> {
    let save = saved_as(document, file).ok()?;
    let files = SourceFiles::new(file, project, &save.added_files);
    let root_path = file.file_name().unwrap_or_default().to_string_lossy();
    let options = CompileOptions {
        app_version: setup.app_version,
        root_path: &root_path,
        ..CompileOptions::default()
    };
    let document = parse_hss(&save.bytes).document;
    read_back(setup, &document, Some(&files), ass, &options).unwrap_or_default()
}

/// The files a save would add, then the ones on disk.
struct SourceFiles<'a> {
    added: &'a [AddedFile],
    disk: FsIncludeResolver,
    loaded: Mutex<Vec<String>>,
}

impl<'a> SourceFiles<'a> {
    fn new(file: &Path, project: Option<&Path>, added: &'a [AddedFile]) -> Self {
        Self {
            added,
            disk: FsIncludeResolver::new(file, project),
            loaded: Mutex::default(),
        }
    }

    fn loaded(&self) -> Vec<String> {
        let loaded = self.loaded.lock();
        loaded.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl IncludeResolver for SourceFiles<'_> {
    fn load(&self, path: &str) -> Result<Vec<u8>, IncludeError> {
        let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
        loaded.push(path.to_owned());
        drop(loaded);
        match self.added.iter().find(|file| file.path == path) {
            Some(file) => Ok(file.bytes.clone()),
            None => self.disk.load(path),
        }
    }
}

struct Made {
    ass: CompiledAss,
    language: Option<String>,
    warnings: Vec<Problem>,
    semantic_warnings: Vec<SemanticWarning>,
    parts: Vec<PathBuf>,
}

impl Made {
    fn export_options(&self, wanted: &ExportOptions) -> ExportOptions {
        let mut options = wanted.clone();
        options.vtt_notes = true;
        options.text_layouts = text_layouts(&self.ass.styles);
        if options.language.is_empty() {
            options.language = self.language.clone().unwrap_or_default().into_bytes();
        }
        options
    }
}

fn compile_source(
    job: &CompileJob<'_>,
    source: &[u8],
    added: &[AddedFile],
) -> Result<Compiled, CompileFailure> {
    let made = compile_ass(job, source, added)?;
    let (bytes, notes) = match job.target {
        Target::Ass { .. } => (made.ass.ass_bytes, Vec::new()),
        Target::Export(format) => {
            let options = made.export_options(&job.export);
            let ass = SubtitleDocument::new(load_ass(&made.ass.ass_bytes).document);
            let result = export_document(&ass, format, &options);
            if !result.refusal.is_empty() {
                return Err(CompileFailure::ExportRefused(result.refusal));
            }
            (result.bytes, result.notes)
        }
    };
    Ok(Compiled {
        bytes,
        warnings: made.warnings,
        semantic_warnings: made.semantic_warnings,
        notes,
        parts: made.parts,
    })
}

/// All or nothing: one block without its Lines refuses the whole file.
fn compile_ass(
    job: &CompileJob<'_>,
    source: &[u8],
    added: &[AddedFile],
) -> Result<Made, CompileFailure> {
    let files = SourceFiles::new(job.file, job.project, added);
    let made = compile_what_runs(job, source, &files)?;
    let not_run = made.ass.not_run.iter();
    let loaded = files.loaded();
    let problems: Vec<Problem> = not_run
        .map(|block| {
            let why = GeneratorFailure::NotSupported;
            Problem::of_block(job.file, source, block, why, &loaded, &files)
        })
        .collect();
    if problems.is_empty() {
        return Ok(made);
    }
    Err(CompileFailure::Refused {
        problems,
        reasons: Vec::new(),
    })
}

/// The file and its warnings, unless it has errors.
fn parse_source(
    job: &CompileJob<'_>,
    source: &[u8],
) -> Result<(HssDocument, Vec<HssDiagnostic>), CompileFailure> {
    let parsed = parse_hss(source);
    let (errors, mut warnings): (Vec<_>, Vec<_>) = parsed
        .diagnostics
        .into_iter()
        .partition(|d| d.severity == HssSeverity::Error);
    if !errors.is_empty() || parsed.document.is_read_only() {
        let reasons = parsed.document.read_only;
        return Err(CompileFailure::Refused {
            problems: errors
                .into_iter()
                .map(|d| Problem::in_file(job.file, source, d))
                .collect(),
            reasons,
        });
    }
    warnings.retain(is_compiler_warning);
    Ok((parsed.document, warnings))
}

/// The options of `job` without the files that go into the ASS.
fn compile_options<'a>(job: &CompileJob<'a>) -> CompileOptions<'a> {
    let (include_sources, embed_fonts) = match job.target {
        Target::Ass {
            include_sources,
            embed_fonts,
        } => (include_sources, embed_fonts),
        Target::Export(_) => (false, false),
    };
    CompileOptions {
        include_sources_for_aegisub: include_sources,
        embed_fonts,
        forced_only: job.forced_only,
        no_sdh: job.no_sdh,
        app_version: job.app_version,
        root_path: job
            .file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default(),
        ..CompileOptions::default()
    }
}

fn compile_what_runs(
    job: &CompileJob<'_>,
    source: &[u8],
    files: &SourceFiles<'_>,
) -> Result<Made, CompileFailure> {
    let (document, warnings) = parse_source(job, source)?;
    let options = compile_options(job);
    let refused = |problems| CompileFailure::Refused {
        problems,
        reasons: Vec::new(),
    };
    let load = |wanted: &[_], key| {
        if options.embed_fonts {
            fonts::load(job.file, source, key, wanted, files).map_err(refused)
        } else {
            Ok(Vec::new())
        }
    };
    let embedded_fonts = load(&document.header.font_files, "font-file")?;
    let embedded_graphics = load(&document.header.graphic_files, "graphic-file")?;
    let options = CompileOptions {
        source_folder: &source_folder(job.file, job.output),
        embedded_fonts: &embedded_fonts,
        embedded_graphics: &embedded_graphics,
        ..options
    };
    let mut ass = compile_to_ass(&document, Some(files), job.generators, &options)
        .map_err(|error| {
            let loaded = files.loaded();
            Problem::of_compile_error(job.file, source, error, &loaded, Some(files))
        })
        .map_err(|problem| refused(vec![problem]))?;
    let mut warnings: Vec<Problem> = warnings
        .into_iter()
        .chain(std::mem::take(&mut ass.diagnostics))
        .map(|d| Problem::in_file(job.file, source, d))
        .collect();
    let loaded = files.loaded();
    let mut seen_includes = std::collections::HashSet::new();
    for rel in &loaded {
        if !rel.to_ascii_lowercase().ends_with(".hss") || !seen_includes.insert(rel.as_str()) {
            continue;
        }
        if let Ok(inc_bytes) = files.load(rel) {
            let inc_file = job.file.with_file_name(rel);
            let inc_parsed = parse_hss(&inc_bytes);
            for diag in inc_parsed.diagnostics {
                if is_compiler_warning(&diag) {
                    warnings.push(Problem::in_file(&inc_file, &inc_bytes, diag));
                }
            }
        }
    }
    warnings.dedup();
    let semantic_warnings = semantic::collect_warnings(
        job.file,
        source,
        &document,
        &ass.styles,
        &loaded,
        Some(files),
    );
    let header = document.header;
    let named = header.font_files.into_iter().chain(header.graphic_files);
    let parts = loaded.into_iter().chain(named.map(|file| file.path));
    let parts = parts.map(|path| job.file.with_file_name(path)).collect();
    Ok(Made {
        ass,
        language: header.language,
        warnings,
        semantic_warnings,
        parts,
    })
}

fn text_layouts(styles: &[StyleBlock]) -> std::collections::BTreeMap<Vec<u8>, TextLayout> {
    styles
        .iter()
        .map(|style| {
            let layout = TextLayout {
                right_to_left: match style.direction {
                    TextDirection::Auto => None,
                    TextDirection::Ltr => Some(false),
                    TextDirection::Rtl => Some(true),
                },
                vertical: style.vertical,
            };
            (style.name.replace(',', ";").into_bytes(), layout)
        })
        .collect()
}
