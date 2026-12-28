use std::path::Path;

pub use hikari_hss::{CheckDiagnostic, CheckReport, CheckSeverity};
use hikari_hss::{
    CompileOptions, IncludeResolver, NoopGeneratorProvider, compile_to_ass, parse_hss,
};
use hikari_hss_session::FsIncludeResolver;

use crate::semantic;
use crate::syntax_hint::SyntaxHintContext;

/// Validates and compile-checks `.hss` source bytes without writing to disk, enriching syntax
/// error diagnostics with context-aware hints and semantic warnings when available.
pub fn check_source(source: &[u8], file: &Path, project: Option<&Path>) -> CheckReport {
    let files = FsIncludeResolver::new(file, project);
    check_source_with_resolver(source, file, Some(&files))
}

/// Validates and compile-checks `.hss` source bytes using an explicit include resolver, enriching
/// syntax error diagnostics with context-aware hints and semantic warnings when available.
pub fn check_source_with_resolver(
    source: &[u8],
    file: &Path,
    resolver: Option<&dyn IncludeResolver>,
) -> CheckReport {
    let report = hikari_hss::check_source_with_resolver(source, file, resolver);
    enrich_report(source, file, resolver, report)
}

fn enrich_report(
    source: &[u8],
    file: &Path,
    resolver: Option<&dyn IncludeResolver>,
    mut report: CheckReport,
) -> CheckReport {
    let ctx = SyntaxHintContext::new(source);
    for diag in &mut report.diagnostics {
        if diag.code == "syntax_error" {
            let excerpt = diag.excerpt.as_deref().unwrap_or("");
            if let Some(hint) = ctx.hint_for_line(diag.line, excerpt) {
                diag.message.push(' ');
                diag.message.push_str(&hint);
            }
        }
        if matches!(
            diag.code.as_str(),
            "unknown_field" | "unknown_flag" | "include_chapters_dropped"
        ) && diag.severity == CheckSeverity::Info
        {
            diag.severity = CheckSeverity::Warning;
        }
        if diag.code == "include_error" && diag.message.starts_with("duplicate id ") {
            diag.code = "include_duplicate_id".to_owned();
        }
    }

    if report.valid {
        let parsed = parse_hss(source);
        let root_path = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let options = CompileOptions {
            root_path,
            ..CompileOptions::default()
        };
        if let Ok(ass) =
            compile_to_ass(&parsed.document, resolver, &NoopGeneratorProvider, &options)
        {
            for warning in semantic::collect_warnings(
                file,
                source,
                &parsed.document,
                &ass.styles,
                &[],
                resolver,
            ) {
                let entry = CheckDiagnostic {
                    line: warning.line,
                    column: warning.column,
                    severity: CheckSeverity::Warning,
                    code: warning.kind.code().to_owned(),
                    message: warning.kind.message(),
                    excerpt: ctx.excerpt(warning.line),
                };
                if !report.diagnostics.contains(&entry) {
                    report.diagnostics.push(entry);
                }
            }
        }
    }

    report
}
