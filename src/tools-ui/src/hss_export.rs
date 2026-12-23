use std::path::{Path, PathBuf};

use gpui::{App, Global};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_export::{
    ExportFormat, ExportOptions, Srv3StyleOptions, set_srv3_style_options, srv3_style_options,
};
use hikari_hss::IncludeError;
use hikari_hss_compile::{CompileFailure, CompileJob, Problem, ProblemKind, Target, export_source};
use hikari_hss_generate::{Generators, Inputs};
use hikari_hss_session::{HssBinding, HssSaveRefusal};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::WorkspaceHandle;
use hikari_workspace::nearest_project_root;

pub use crate::export_dialog::refusal_text;

/// The version that compiled files name as their maker.
pub struct AppVersion(pub String);

impl Global for AppVersion {}

/// Gives what the blocks of an open `.hss` need to make their Lines.
pub struct GeneratorInputs(pub fn(DocumentId, &App) -> Inputs);

impl Global for GeneratorInputs {}

/// What compiling an open `.hss` needs besides its Document, so any thread can do it.
#[derive(Clone, Debug)]
pub struct HssExport {
    file: PathBuf,
    project: Option<PathBuf>,
    app_version: String,
    version: HssVersion,
    contents: AssContents,
    inputs: Inputs,
}

/// Which Lines of a `.hss` an exported file gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum HssVersion {
    #[default]
    Everything,
    ForcedOnly,
    /// Without the Lines that describe sound.
    NoSoundLines,
}

/// What an ASS made from a `.hss` has besides its Lines and styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssContents {
    /// The fonts and graphics that belong to the `.hss`.
    pub embed_files: bool,
    /// The karaoke and templates as Aegisub reads them.
    pub include_sources: bool,
}

impl Default for AssContents {
    fn default() -> Self {
        Self {
            embed_files: true,
            include_sources: false,
        }
    }
}

/// Why an open `.hss` wasn't exported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HssNotExported {
    StyleOptions,
    NotCompiled(CompileFailure),
}

impl HssExport {
    /// `None` when `id` isn't an open `.hss`.
    pub fn of(id: DocumentId, cx: &App) -> Option<Self> {
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        HssBinding::of(workspace.session(id, cx)?.document())?;
        let file = workspace.destination(id).map_or_else(
            || std::env::temp_dir().join("untitled.hss"),
            Path::to_path_buf,
        );
        let app_version = cx.try_global::<AppVersion>().map_or_else(
            || env!("CARGO_PKG_VERSION").to_owned(),
            |version| version.0.clone(),
        );
        Some(Self {
            project: nearest_project_root(&file),
            file,
            app_version,
            version: HssVersion::default(),
            contents: AssContents::default(),
            inputs: cx
                .try_global::<GeneratorInputs>()
                .map(|inputs| (inputs.0)(id, cx))
                .unwrap_or_default(),
        })
    }

    pub fn with_contents(self, contents: AssContents) -> Self {
        Self { contents, ..self }
    }

    pub fn as_version(&self, version: HssVersion) -> Self {
        Self {
            version,
            ..self.clone()
        }
    }

    /// The ASS that `document` compiles to, and `options` for it. A Line keeps its id.
    pub fn compile(
        &self,
        document: &SubtitleDocument,
        output: &Path,
        format: ExportFormat,
        options: &ExportOptions,
    ) -> Result<(SubtitleDocument, ExportOptions), HssNotExported> {
        let target = match format {
            ExportFormat::Ass => Target::Ass {
                include_sources: self.contents.include_sources,
                embed_fonts: self.contents.embed_files,
            },
            other => Target::Export(other),
        };
        let job = CompileJob {
            file: &self.file,
            project: self.project.as_deref(),
            output,
            target,
            forced_only: self.version == HssVersion::ForcedOnly,
            no_sdh: self.version == HssVersion::NoSoundLines,
            app_version: &self.app_version,
            export: options.clone(),
            generators: &Generators {
                inputs: self.inputs.clone(),
            },
        };
        let source = export_source(document, &job).map_err(HssNotExported::NotCompiled)?;
        Ok((source.document, source.options))
    }
}

impl HssNotExported {
    pub fn text(&self, cx: &App) -> String {
        let key = match self {
            Self::StyleOptions => "export-the-style-options-can-t",
            Self::NotCompiled(CompileFailure::Refused { problems, .. }) if !problems.is_empty() => {
                return problem_text(&problems[0], cx);
            }
            Self::NotCompiled(CompileFailure::NotSaveable(HssSaveRefusal::ReadOnly(_))) => {
                "export-hss-is-read-only"
            }
            Self::NotCompiled(_) => "export-hss-not-saveable",
        };
        crate::with_app_i18n(cx, |i18n| i18n.get(key).into_owned())
    }
}

fn problem_text(problem: &Problem, cx: &App) -> String {
    let name = problem.file.file_name().unwrap_or_default();
    let mut args = FluentArgs::new();
    if let ProblemKind::File(IncludeError::NotFound(missing)) = &problem.kind {
        args.set("file", FluentValue::from(missing.as_str()));
        return crate::with_app_i18n(cx, |i18n| i18n.format("export-hss-misses-a-file", &args));
    }
    args.set("file", FluentValue::from(name.to_string_lossy()));
    args.set("line", FluentValue::from(problem.line.to_string()));
    crate::with_app_i18n(cx, |i18n| i18n.format("export-hss-has-a-problem", &args))
}

/// `wanted` as `document` can save it: an included style keeps the options its own file gives it.
pub(crate) fn srv3_options_to_save(
    document: &SubtitleDocument,
    wanted: &[Srv3StyleOptions],
) -> Vec<Srv3StyleOptions> {
    let Some(binding) = HssBinding::of(document) else {
        return wanted.to_vec();
    };
    let included = |options: &Srv3StyleOptions| binding.is_included_style(&options.style);
    let own = wanted.iter().filter(|options| !included(options)).cloned();
    let kept = srv3_style_options(document);
    own.chain(kept.into_iter().filter(included)).collect()
}

pub(crate) fn set_compiled_srv3_options(
    compiled: &mut SubtitleDocument,
    wanted: Option<&Vec<Srv3StyleOptions>>,
) -> Result<(), HssNotExported> {
    match wanted {
        Some(wanted) if !set_srv3_style_options(compiled, wanted) => {
            Err(HssNotExported::StyleOptions)
        }
        _ => Ok(()),
    }
}
