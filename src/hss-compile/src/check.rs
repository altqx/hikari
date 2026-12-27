use std::path::Path;

use hikari_hss::IncludeResolver;
pub use hikari_hss::{CheckDiagnostic, CheckReport, CheckSeverity};

use crate::syntax_hint::SyntaxHintContext;

/// Validates and compile-checks `.hss` source bytes without writing to disk, enriching syntax
/// error diagnostics with context-aware hints when available.
pub fn check_source(source: &[u8], file: &Path, project: Option<&Path>) -> CheckReport {
    enrich_report(source, hikari_hss::check_source(source, file, project))
}

/// Validates and compile-checks `.hss` source bytes using an explicit include resolver, enriching
/// syntax error diagnostics with context-aware hints when available.
pub fn check_source_with_resolver(
    source: &[u8],
    file: &Path,
    resolver: Option<&dyn IncludeResolver>,
) -> CheckReport {
    enrich_report(
        source,
        hikari_hss::check_source_with_resolver(source, file, resolver),
    )
}

fn enrich_report(source: &[u8], mut report: CheckReport) -> CheckReport {
    if !report
        .diagnostics
        .iter()
        .any(|diag| diag.code == "syntax_error")
    {
        return report;
    }
    let ctx = SyntaxHintContext::new(source);
    for diag in &mut report.diagnostics {
        if diag.code == "syntax_error" {
            let excerpt = diag.excerpt.as_deref().unwrap_or("");
            if let Some(hint) = ctx.hint_for_line(diag.line, excerpt) {
                diag.message.push(' ');
                diag.message.push_str(&hint);
            }
        }
    }
    report
}
