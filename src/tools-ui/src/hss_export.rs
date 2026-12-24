use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Global};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_export::{
    ExportFormat, ExportOptions, Srv3StyleOptions, set_srv3_style_options, srv3_style_options,
};
use hikari_hss::{GeneratorProvider, IncludeError};
use hikari_hss_compile::{
    CompileFailure, CompileJob, ExportSource, Problem, ProblemKind, Target, export_source,
};
use hikari_hss_generate::Generators;
use hikari_hss_session::{HssBinding, HssSaveRefusal};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{SettingsHandle, WorkspaceHandle};
use hikari_workspace::nearest_project_root;

pub use crate::export_dialog::refusal_text;

/// The version that compiled files name as their maker.
pub struct AppVersion(pub String);

impl Global for AppVersion {}

type Exported = Result<ExportSource, CompileFailure>;
type Export<'a> = dyn Fn(&dyn GeneratorProvider) -> Exported + 'a;

pub type RunExport = dyn Fn(&Path, &Export<'_>) -> Exported + Send + Sync;

/// Runs an export of the `.hss` at the path with what makes its Lines.
#[derive(Clone)]
pub struct WithGenerators(pub Arc<RunExport>);

impl Default for WithGenerators {
    fn default() -> Self {
        Self(Arc::new(|_, export| export(&Generators::default())))
    }
}

impl fmt::Debug for WithGenerators {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WithGenerators")
    }
}

/// Gives what makes the Lines of an open `.hss`.
pub struct GeneratorsOf(pub fn(DocumentId, &App) -> WithGenerators);

impl Global for GeneratorsOf {}

pub type Answered = Box<dyn FnOnce(bool, &mut App)>;

/// Asks whether the Lua of an open `.hss` may run, and tells the answer.
pub struct AskAboutLua(pub fn(DocumentId, Answered, &mut App));

impl Global for AskAboutLua {}

/// What compiling an open `.hss` needs besides its Document, so any thread can do it.
#[derive(Clone, Debug)]
pub struct HssExport {
    file: PathBuf,
    project: Option<PathBuf>,
    app_version: String,
    version: HssVersion,
    contents: AssContents,
    generators: WithGenerators,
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
            generators: cx
                .try_global::<GeneratorsOf>()
                .map(|generators| (generators.0)(id, cx))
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
        let export = |generators: &dyn GeneratorProvider| {
            let job = CompileJob {
                file: &self.file,
                project: self.project.as_deref(),
                output,
                target,
                forced_only: self.version == HssVersion::ForcedOnly,
                no_sdh: self.version == HssVersion::NoSoundLines,
                app_version: &self.app_version,
                export: options.clone(),
                generators,
            };
            export_source(document, &job)
        };
        let source = (self.generators.0)(&self.file, &export);
        let source = source.map_err(HssNotExported::NotCompiled)?;
        Ok((source.document, source.options))
    }
}

impl HssNotExported {
    pub fn text(&self, cx: &App) -> String {
        let key = match self {
            Self::StyleOptions => "export-the-style-options-can-t",
            Self::NotCompiled(CompileFailure::Refused { problems, .. }) if !problems.is_empty() => {
                return export_problem_text(&problems[0], cx);
            }
            Self::NotCompiled(CompileFailure::NotSaveable(HssSaveRefusal::ReadOnly(_))) => {
                "export-hss-is-read-only"
            }
            Self::NotCompiled(_) => "export-hss-not-saveable",
        };
        crate::with_app_i18n(cx, |i18n| i18n.get(key).into_owned())
    }
}

fn export_problem_text(problem: &Problem, cx: &App) -> String {
    let mut args = FluentArgs::new();
    if let ProblemKind::File(IncludeError::NotFound(missing)) = &problem.kind {
        args.set("file", FluentValue::from(missing.as_str()));
        return crate::with_app_i18n(cx, |i18n| i18n.format("export-hss-misses-a-file", &args));
    }
    let name = problem.file.file_name().unwrap_or_default();
    let why = crate::file_problems::problem_text(&problem.kind, cx);
    args.set("row", FluentValue::from(problem.line.to_string()));
    args.set(
        "file",
        FluentValue::from(name.to_string_lossy().into_owned()),
    );
    args.set("why", FluentValue::from(why.to_string()));
    crate::with_app_i18n(cx, |i18n| i18n.format("export-hss-has-a-problem", &args))
}

const REMEMBERED_ASS_FILES: usize = 100;

fn remembered(cx: &App) -> Vec<String> {
    let settings = cx.try_global::<SettingsHandle>();
    settings.map_or_else(Vec::new, |settings| {
        let settings = settings.0.read(cx);
        settings.list(ids::WORKSPACE_FINISHED_ASS, WindowId(0))
    })
}

/// Keeps the place of an ASS that an export made of `hss`, for [`finished_ass_of`].
pub fn remember_finished_ass(hss: &HssExport, ass: &Path, cx: &mut App) {
    let row = |ass: &Path| {
        let row = [hss.file.to_str()?, ass.to_str()?];
        let fits = |path: &str| !path.contains(['\t', '\n']);
        row.into_iter().all(fits).then(|| row.join("\t"))
    };
    let Some((row, settings)) = row(ass).zip(cx.try_global::<SettingsHandle>().cloned()) else {
        return;
    };
    let mut rows = remembered(cx);
    let of_this = format!("{}\t", hss.file.display());
    rows.retain(|other| !other.starts_with(&of_this));
    rows.insert(0, row);
    rows.truncate(REMEMBERED_ASS_FILES);
    let _ = settings.0.update(cx, |settings, cx| {
        settings.set(ids::WORKSPACE_FINISHED_ASS, SettingValue::List(rows), cx)
    });
}

/// The ASS that the last export of `hss` made.
pub fn finished_ass_of(hss: &Path, cx: &App) -> Option<PathBuf> {
    let rows = remembered(cx);
    let mut rows = rows.iter().filter_map(|row| row.split_once('\t'));
    let (_, ass) = rows.find(|(of, _)| Path::new(of) == hss)?;
    Some(PathBuf::from(ass))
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
