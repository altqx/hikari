use std::path::Path;

use hikari_ass::load_ass;
use hikari_hss::{
    CompileOptions, HssDiagnosticKind, HssSeverity, IncludeError, IncludeResolver,
    NoopGeneratorProvider, ParseLimits, ReadOnlyReason, compile_to_ass, parse_hss_with_limits,
};

use crate::{Problem, ProblemKind, SourceFiles};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckSeverity {
    Error,
    Warning,
    Info,
}

impl CheckSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckDiagnostic {
    pub line: usize,
    pub column: usize,
    pub severity: CheckSeverity,
    pub code: String,
    pub message: String,
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub valid: bool,
    pub diagnostics: Vec<CheckDiagnostic>,
    pub block_count: usize,
    pub compiled_lines: Option<usize>,
}

fn severity_of(severity: HssSeverity) -> CheckSeverity {
    match severity {
        HssSeverity::Error => CheckSeverity::Error,
        HssSeverity::Warning => CheckSeverity::Warning,
        HssSeverity::Info => CheckSeverity::Info,
    }
}

fn describe_source_kind(kind: &HssDiagnosticKind) -> (&'static str, String) {
    match kind {
        HssDiagnosticKind::InvalidUtf8 => ("invalid_utf8", "Source is not valid UTF-8.".to_owned()),
        HssDiagnosticKind::InputTooLarge { limit, actual } => (
            "input_too_large",
            format!("Input is {actual} bytes, exceeding the {limit}-byte limit."),
        ),
        HssDiagnosticKind::BlockLimitExceeded { limit } => (
            "block_limit_exceeded",
            format!("Exceeded maximum of {limit} blocks."),
        ),
        HssDiagnosticKind::FieldLimitExceeded { limit } => (
            "field_limit_exceeded",
            format!("Exceeded maximum of {limit} fields in a block."),
        ),
        HssDiagnosticKind::BodyLineLimitExceeded { limit } => (
            "body_line_limit_exceeded",
            format!("Exceeded maximum of {limit} body lines."),
        ),
        HssDiagnosticKind::MissingHeader => (
            "missing_header",
            "Missing `HikariSub Source 1` header on line 1.".to_owned(),
        ),
        HssDiagnosticKind::InvalidHeader => (
            "invalid_header",
            "Invalid `HikariSub Source` header.".to_owned(),
        ),
        HssDiagnosticKind::UnsupportedVersion { found } => (
            "unsupported_version",
            format!("Unsupported .hss version {found}."),
        ),
        HssDiagnosticKind::UnsupportedEngine {
            found,
            max_supported,
        } => (
            "unsupported_engine",
            format!("Unsupported engine {found} (max supported {max_supported})."),
        ),
        HssDiagnosticKind::UnknownRequiredFeature { feature } => (
            "unknown_required_feature",
            format!("Unknown required feature `{feature}`."),
        ),
        HssDiagnosticKind::UnsupportedTextFormat { format } => (
            "unsupported_text_format",
            format!("Unsupported text format `{format}`."),
        ),
        HssDiagnosticKind::GitConflictMarker => (
            "git_conflict_marker",
            "Git merge conflict marker found in .hss source.".to_owned(),
        ),
        HssDiagnosticKind::SyntaxError => {
            ("syntax_error", "Syntax error in .hss source.".to_owned())
        }
        HssDiagnosticKind::HeaderFlagNotAllowed { key } => (
            "header_flag_not_allowed",
            format!("Header flag `{key}` is not allowed."),
        ),
        HssDiagnosticKind::HeaderBodyNotAllowed { key } => (
            "header_body_not_allowed",
            format!("Header key `{key}` does not allow a body."),
        ),
        HssDiagnosticKind::InvalidId { raw } => {
            ("invalid_id", format!("Invalid block id `{raw}`."))
        }
        HssDiagnosticKind::DuplicateId {
            original,
            reassigned,
        } => (
            "duplicate_id",
            format!(
                "Duplicate block id `{}`; reassigned to `{}`.",
                original.as_str(),
                reassigned.as_str()
            ),
        ),
        HssDiagnosticKind::DanglingReference { field, target } => (
            "dangling_reference",
            format!(
                "Field `{field}` references unknown id `{}`.",
                target.as_str()
            ),
        ),
        HssDiagnosticKind::RepeatedKey { key } => {
            ("repeated_key", format!("Repeated field key `{key}`."))
        }
        HssDiagnosticKind::InvalidTime { raw } => {
            ("invalid_time", format!("Invalid time value `{raw}`."))
        }
        HssDiagnosticKind::NegativeTimeNotAllowed { raw } => (
            "negative_time_not_allowed",
            format!("Negative time `{raw}` is not allowed here."),
        ),
        HssDiagnosticKind::InvalidNumber { key, raw } => (
            "invalid_number",
            format!("Invalid numeric value `{raw}` for `{key}`."),
        ),
        HssDiagnosticKind::InvalidColour { key, raw } => (
            "invalid_colour",
            format!("Invalid colour value `{raw}` for `{key}`."),
        ),
        HssDiagnosticKind::InvalidFieldValue { key, raw } => (
            "invalid_field_value",
            format!("Invalid value `{raw}` for field `{key}`."),
        ),
        HssDiagnosticKind::MissingRequiredField { key } => (
            "missing_required_field",
            format!("Missing required field `{key}`."),
        ),
        HssDiagnosticKind::DuplicateStyle { name } => {
            ("duplicate_style", format!("Duplicate style name `{name}`."))
        }
        HssDiagnosticKind::DuplicatePlugin { plugin_id } => (
            "duplicate_plugin",
            format!("Duplicate plugin block `{plugin_id}`."),
        ),
        HssDiagnosticKind::DuplicateDefaultEdition => (
            "duplicate_default_edition",
            "Multiple default editions declared.".to_owned(),
        ),
        HssDiagnosticKind::DuplicateGeneratorForLine { line_id } => (
            "duplicate_generator_for_line",
            format!("Multiple generators target line `{}`.", line_id.as_str()),
        ),
        HssDiagnosticKind::ChapterParentCycle { chapter_id } => (
            "chapter_parent_cycle",
            format!("Chapter `{}` forms a parent cycle.", chapter_id.as_str()),
        ),
        HssDiagnosticKind::InvalidChapterParent { chapter_id, target } => (
            "invalid_chapter_parent",
            format!(
                "Chapter `{}` references invalid parent `{}`.",
                chapter_id.as_str(),
                target.as_str()
            ),
        ),
        HssDiagnosticKind::ChapterWithoutEndInOrderedEdition { chapter_id } => (
            "chapter_without_end",
            format!(
                "Chapter `{}` in ordered edition is missing an end time.",
                chapter_id.as_str()
            ),
        ),
        HssDiagnosticKind::SyllableOrderDecreasing => (
            "syllable_order_decreasing",
            "Karaoke syllable times must not decrease.".to_owned(),
        ),
        HssDiagnosticKind::SyllablePastBlockEnd => (
            "syllable_past_block_end",
            "Karaoke syllable extends past the block end time.".to_owned(),
        ),
        HssDiagnosticKind::BodyEndsWithEmptyLine { key } => (
            "body_ends_with_empty_line",
            format!("Body of `{key}` ends with an empty line."),
        ),
        HssDiagnosticKind::LineMissingText => (
            "line_missing_text",
            "Line block is missing its `>` text body.".to_owned(),
        ),
        HssDiagnosticKind::LineMultipleText => (
            "line_multiple_text",
            "Line block has multiple `>` text bodies.".to_owned(),
        ),
        HssDiagnosticKind::LineTextNotLast => (
            "line_text_not_last",
            "Line `>` text body must appear after all fields.".to_owned(),
        ),
        HssDiagnosticKind::UnknownField { key } => {
            ("unknown_field", format!("Unknown field `{key}`."))
        }
        HssDiagnosticKind::UnknownFlag { flag } => {
            ("unknown_flag", format!("Unknown flag `{flag}`."))
        }
        HssDiagnosticKind::UnknownBlockKind { kind } => (
            "unknown_block_kind",
            format!("Unknown block kind `{kind}`."),
        ),
        HssDiagnosticKind::IncludeCycle { chain } => (
            "include_cycle",
            format!("Include cycle detected: {}.", chain.join(" -> ")),
        ),
        HssDiagnosticKind::IncludeCrossFileDuplicateId {
            id,
            first_file,
            second_file,
        } => (
            "include_duplicate_id",
            format!(
                "Duplicate id `{}` across `{first_file}` and `{second_file}`.",
                id.as_str()
            ),
        ),
        HssDiagnosticKind::IncludePlayResMismatch { file } => (
            "include_playres_mismatch",
            format!("Included file `{file}` has a different PlayRes."),
        ),
        HssDiagnosticKind::IncludeChaptersDropped { file } => (
            "include_chapters_dropped",
            format!("Chapters from included file `{file}` are ignored."),
        ),
        HssDiagnosticKind::ChangeWithoutLine { change, source } => (
            "change_without_line",
            format!(
                "Change `{}` targets missing generated line from `{}`.",
                change.as_str(),
                source.as_str()
            ),
        ),
        HssDiagnosticKind::ScriptPathDoesNotFitAss { path } => (
            "script_path_not_ass",
            format!("Automation script path `{path}` cannot be represented in ASS."),
        ),
        HssDiagnosticKind::ScriptFoundByImport { path } => (
            "script_found_by_import",
            format!("Automation script `{path}` was resolved relative to the file."),
        ),
    }
}

fn describe_include_error(error: &IncludeError) -> (&'static str, String) {
    match error {
        IncludeError::NotFound(path) => (
            "include_not_found",
            format!("Included file `{path}` not found."),
        ),
        IncludeError::AbsolutePathNotAllowed(path) => (
            "include_absolute_path",
            format!("Absolute include path `{path}` is not allowed."),
        ),
        IncludeError::OutsideProject(path) => (
            "include_outside_project",
            format!("Include path `{path}` escapes the project folder."),
        ),
        IncludeError::InvalidPath(path) => (
            "include_invalid_path",
            format!("Invalid include path `{path}`."),
        ),
        IncludeError::UnreadableInclude { path, .. } => (
            "include_unreadable",
            format!("Included file `{path}` has parse errors."),
        ),
        other => ("include_error", format!("{other}")),
    }
}

fn describe_problem(problem: &Problem) -> (&'static str, String) {
    match &problem.kind {
        ProblemKind::Source(kind) => describe_source_kind(kind),
        ProblemKind::File(err) => describe_include_error(err),
        ProblemKind::FileChanged(path) => (
            "file_changed",
            format!("Asset `{path}` changed since its SHA-256 digest was recorded."),
        ),
        ProblemKind::Generator(failure) => (
            "generator_failure",
            format!("Generator failed: {failure:?}"),
        ),
        ProblemKind::FontNotFound(family) => (
            "font_not_found",
            format!("Font family `{family}` was not found."),
        ),
        ProblemKind::VideoNotRead(name) => (
            "video_not_read",
            format!("Video `{name}` could not be read."),
        ),
        ProblemKind::IncludesNotLoaded => (
            "includes_not_loaded",
            "Document has includes that could not be resolved.".to_owned(),
        ),
        ProblemKind::CannotCompile(reasons) => {
            let text = reasons
                .iter()
                .map(|r| match r {
                    ReadOnlyReason::HigherVersion(v) => format!("higher version {v}"),
                    ReadOnlyReason::HigherEngine(e) => format!("higher engine {e}"),
                    ReadOnlyReason::UnknownRequiredFeature(f) => format!("unknown feature `{f}`"),
                    ReadOnlyReason::UnsupportedTextFormat(f) => format!("unsupported format `{f}`"),
                    ReadOnlyReason::ParseErrors => "parse errors".to_owned(),
                    ReadOnlyReason::GitConflictMarkers => "git conflict markers".to_owned(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            (
                "cannot_compile",
                format!("Document cannot compile: {text}."),
            )
        }
    }
}

/// Validates and compile-checks `.hss` source bytes without writing to disk.
pub fn check_source(source: &[u8], file: &Path, project: Option<&Path>) -> CheckReport {
    let files = SourceFiles::new(file, project, &[]);
    check_source_with_resolver(source, file, Some(&files))
}

/// Validates and compile-checks `.hss` source bytes using an explicit include resolver.
pub fn check_source_with_resolver(
    source: &[u8],
    file: &Path,
    resolver: Option<&dyn IncludeResolver>,
) -> CheckReport {
    let parsed = parse_hss_with_limits(source, ParseLimits::default());
    let block_count = parsed.document.blocks.len();
    let mut diagnostics = Vec::with_capacity(parsed.diagnostics.len());

    for diag in &parsed.diagnostics {
        let severity = severity_of(diag.severity);
        let excerpt = (!diag.excerpt.is_empty()).then(|| diag.excerpt.clone());
        let problem = Problem::in_file(file, source, diag.clone());
        let (code, message) = describe_problem(&problem);
        diagnostics.push(CheckDiagnostic {
            line: problem.line,
            column: problem.column,
            severity,
            code: code.to_owned(),
            message,
            excerpt,
        });
    }

    let has_parse_error = diagnostics
        .iter()
        .any(|d| d.severity == CheckSeverity::Error);
    if has_parse_error || parsed.document.is_read_only() {
        if !has_parse_error && !parsed.document.read_only.is_empty() {
            let problem = Problem {
                file: file.to_path_buf(),
                line: 1,
                column: 1,
                kind: ProblemKind::CannotCompile(parsed.document.read_only.clone()),
            };
            let (code, message) = describe_problem(&problem);
            diagnostics.push(CheckDiagnostic {
                line: 1,
                column: 1,
                severity: CheckSeverity::Error,
                code: code.to_owned(),
                message,
                excerpt: None,
            });
        }
        return CheckReport {
            valid: false,
            diagnostics,
            block_count,
            compiled_lines: None,
        };
    }

    let root_path = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let options = CompileOptions {
        root_path,
        ..CompileOptions::default()
    };

    let compiled_lines =
        match compile_to_ass(&parsed.document, resolver, &NoopGeneratorProvider, &options) {
            Ok(ass) => {
                for diag in ass.diagnostics {
                    let severity = severity_of(diag.severity);
                    let excerpt = (!diag.excerpt.is_empty()).then(|| diag.excerpt.clone());
                    let problem = Problem::in_file(file, source, diag);
                    let (code, message) = describe_problem(&problem);
                    let entry = CheckDiagnostic {
                        line: problem.line,
                        column: problem.column,
                        severity,
                        code: code.to_owned(),
                        message,
                        excerpt,
                    };
                    if !diagnostics.contains(&entry) {
                        diagnostics.push(entry);
                    }
                }
                Some(load_ass(&ass.ass_bytes).document.lines().count())
            }
            Err(error) => {
                let problem = Problem::of_compile_error(file, source, error, None);
                let (code, message) = describe_problem(&problem);
                diagnostics.push(CheckDiagnostic {
                    line: problem.line,
                    column: problem.column,
                    severity: CheckSeverity::Error,
                    code: code.to_owned(),
                    message,
                    excerpt: None,
                });
                None
            }
        };

    let valid = !diagnostics
        .iter()
        .any(|d| d.severity == CheckSeverity::Error);
    CheckReport {
        valid,
        diagnostics,
        block_count,
        compiled_lines,
    }
}
