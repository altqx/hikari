use gpui::{App, SharedString};
use hikari_hss::HssDiagnosticKind;

use super::dialog_window::{tr, tr_args};

fn with(cx: &App, key: &str, name: &str, value: &str) -> SharedString {
    tr_args(cx, key, &[(name, value.to_owned())])
}

/// What `kind` says is wrong, as one sentence.
pub(crate) fn diagnostic_text(kind: &HssDiagnosticKind, cx: &App) -> SharedString {
    use HssDiagnosticKind as Kind;
    let value = |key: &str, raw: &str| {
        let args = [("key", key.to_owned()), ("value", raw.to_owned())];
        tr_args(cx, "hss-problem-value", &args)
    };
    match kind {
        Kind::InvalidUtf8 => tr(cx, "hss-problem-not-utf8"),
        Kind::InputTooLarge { .. }
        | Kind::BlockLimitExceeded { .. }
        | Kind::FieldLimitExceeded { .. }
        | Kind::BodyLineLimitExceeded { .. } => tr(cx, "hss-problem-too-large"),
        Kind::MissingHeader | Kind::InvalidHeader => tr(cx, "hss-problem-first-line"),
        Kind::UnsupportedVersion { .. } | Kind::UnsupportedEngine { .. } => {
            tr(cx, "hss-problem-newer-version")
        }
        Kind::UnknownRequiredFeature { feature } => {
            with(cx, "hss-problem-unknown-feature", "name", feature)
        }
        Kind::UnsupportedTextFormat { format } => {
            with(cx, "hss-problem-text-format", "name", format)
        }
        Kind::GitConflictMarker => tr(cx, "hss-problem-git-conflict"),
        Kind::SyntaxError => tr(cx, "hss-problem-syntax"),
        Kind::HeaderFlagNotAllowed { key } => with(cx, "hss-problem-needs-value", "key", key),
        Kind::HeaderBodyNotAllowed { key } => with(cx, "hss-problem-no-body", "key", key),
        Kind::InvalidId { raw } => with(cx, "hss-problem-id", "value", raw),
        Kind::DuplicateId { original, .. } => {
            with(cx, "hss-problem-same-id", "id", original.as_str())
        }
        Kind::IncludeCrossFileDuplicateId { id, .. } => {
            with(cx, "hss-problem-same-id", "id", id.as_str())
        }
        Kind::DanglingReference { field, target } => {
            let args = [("key", field.clone()), ("id", target.to_string())];
            tr_args(cx, "hss-problem-no-such-id", &args)
        }
        Kind::RepeatedKey { key } => with(cx, "hss-problem-repeated", "key", key),
        Kind::InvalidTime { raw } => with(cx, "hss-problem-time", "value", raw),
        Kind::NegativeTimeNotAllowed { raw } => with(cx, "hss-problem-negative-time", "value", raw),
        Kind::InvalidNumber { key, raw }
        | Kind::InvalidColour { key, raw }
        | Kind::InvalidFieldValue { key, raw } => value(key, raw),
        Kind::MissingRequiredField { key } => with(cx, "hss-problem-missing", "key", key),
        Kind::DuplicateStyle { name } => with(cx, "hss-problem-same-style", "name", name),
        Kind::DuplicatePlugin { plugin_id } => {
            with(cx, "hss-problem-same-plugin", "name", plugin_id)
        }
        Kind::DuplicateDefaultEdition => tr(cx, "hss-problem-default-editions"),
        Kind::DuplicateGeneratorForLine { line_id } => {
            with(cx, "hss-problem-two-effects", "id", line_id.as_str())
        }
        Kind::ChapterParentCycle { .. } | Kind::InvalidChapterParent { .. } => {
            tr(cx, "hss-problem-chapter-parent")
        }
        Kind::SyllableOrderDecreasing => tr(cx, "hss-problem-syllable-order"),
        Kind::SyllablePastBlockEnd => tr(cx, "hss-problem-syllable-end"),
        Kind::BodyEndsWithEmptyLine { key } => with(cx, "hss-problem-empty-end", "key", key),
        Kind::LineMissingText => tr(cx, "hss-problem-no-text"),
        Kind::LineMultipleText | Kind::LineTextNotLast => tr(cx, "hss-problem-text-last"),
        Kind::UnknownField { key: name }
        | Kind::UnknownFlag { flag: name }
        | Kind::UnknownBlockKind { kind: name } => with(cx, "hss-problem-unknown", "name", name),
        Kind::IncludeCycle { .. } => tr(cx, "hss-problem-include-cycle"),
        Kind::IncludePlayResMismatch { .. } => tr(cx, "hss-problem-playres"),
        Kind::IncludeChaptersDropped { .. } => tr(cx, "hss-problem-chapters-dropped"),
        Kind::ChangeWithoutLine { .. } => tr(cx, "hss-problem-change-without-line"),
        Kind::ScriptPathDoesNotFitAss { path } => with(cx, "hss-problem-script-path", "file", path),
        Kind::ScriptFoundByImport { path } => with(cx, "hss-problem-script-found", "file", path),
    }
}
