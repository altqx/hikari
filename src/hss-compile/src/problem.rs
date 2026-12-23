use hikari_hss::{
    CompileError, HssDiagnostic, HssDiagnosticKind, HssId, IncludeError, ReadOnlyReason,
};
use hikari_hss_session::HssSaveRefusal;
use std::path::{Path, PathBuf};

/// Something wrong at a place in a source file, counted from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    Source(HssDiagnosticKind),
    /// An include, font or graphic that can't be read.
    File(IncludeError),
    /// A font or graphic whose SHA-256 isn't the one written beside it.
    FileChanged(String),
    Generator(String),
    /// A template, graph, effect or motion block that nothing ran, so its Lines aren't in the result.
    NotRun(HssId),
}

/// Why nothing was compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileFailure {
    NotHss,
    Unreadable(std::io::ErrorKind),
    /// The Document has an edit that its file can't hold.
    NotSaveable(HssSaveRefusal),
    Refused {
        problems: Vec<Problem>,
        reasons: Vec<ReadOnlyReason>,
    },
    /// The exporter's own reason.
    ExportRefused(String),
}

impl Problem {
    pub(crate) fn in_file(root: &Path, source: &[u8], diagnostic: HssDiagnostic) -> Self {
        let file = match &diagnostic.kind {
            HssDiagnosticKind::IncludePlayResMismatch { file }
            | HssDiagnosticKind::IncludeChaptersDropped { file } => root.with_file_name(file),
            _ => root.to_path_buf(),
        };
        let line = match &diagnostic.kind {
            HssDiagnosticKind::ScriptPathDoesNotFitAss { path } => {
                field_line(source, "automation", path)
            }
            _ => diagnostic.pos.line.max(1),
        };
        Self {
            file,
            line,
            column: diagnostic.pos.column.max(1),
            kind: ProblemKind::Source(diagnostic.kind),
        }
    }

    pub(crate) fn of_compile_error(root: &Path, source: &[u8], error: CompileError) -> Self {
        let in_root = |line, kind| Self {
            file: root.to_path_buf(),
            line,
            column: 1,
            kind,
        };
        match error {
            CompileError::Include(IncludeError::UnreadableInclude { path, pos }) => Self {
                file: root.with_file_name(&path),
                line: pos.line.max(1),
                column: pos.column.max(1),
                kind: ProblemKind::File(IncludeError::UnreadableInclude { path, pos }),
            },
            CompileError::Include(error) => {
                let path = match &error {
                    IncludeError::AbsolutePathNotAllowed(path)
                    | IncludeError::OutsideProject(path)
                    | IncludeError::InvalidPath(path)
                    | IncludeError::NotFound(path) => path.as_str(),
                    _ => "",
                };
                in_root(
                    field_line(source, "include", path),
                    ProblemKind::File(error),
                )
            }
            CompileError::Generator(message) => in_root(1, ProblemKind::Generator(message)),
            CompileError::CannotCompile(_) | CompileError::IncludeResolverRequired => {
                in_root(1, ProblemKind::Generator(error.to_string()))
            }
        }
    }
}

/// The text line of the block with `id`.
pub(crate) fn block_line(source: &[u8], id: &HssId) -> Option<usize> {
    let source = String::from_utf8_lossy(source);
    let names_id = |line: &str| {
        let head = line.strip_prefix('[').and_then(|line| line.split_once(']'));
        head.is_some_and(|(head, _)| head.split_whitespace().any(|word| word == id.as_str()))
    };
    source.lines().position(names_id).map(|at| at + 1)
}

/// The text line of the `key` field that names `path`, or of the first one with that key.
pub(crate) fn field_line(source: &[u8], key: &str, path: &str) -> usize {
    let source = String::from_utf8_lossy(source);
    let fields = || {
        source
            .lines()
            .enumerate()
            .filter_map(|(i, line)| Some((i + 1, line.strip_prefix(key)?.strip_prefix(": ")?)))
    };
    fields()
        .find(|(_, value)| value.starts_with(path))
        .or_else(|| fields().next())
        .map_or(1, |(line, _)| line)
}
