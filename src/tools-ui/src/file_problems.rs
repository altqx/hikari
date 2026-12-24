use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, StyledText, div, px,
};
use hikari_document::SubtitleDocument;
use hikari_hss::{GeneratorFailure, HssDiagnosticKind, HssSeverity, IncludeError, ReadOnlyReason};
use hikari_hss_compile::ProblemKind;
use hikari_hss_session::{FilePlace, FileProblem, FileProblemCause, FileProblems, NearestLine};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::controls::{ControlColours, RADIUS, rgba};
use hikari_theme::{TypeRole, UiFont};
use hikari_tools::problems::ProblemSeverity;

use crate::with_app_i18n;

pub(crate) const FILE_SOURCE: &str = "hss-file";
const ROWS_AROUND: usize = 2;
const SHOWN_BEFORE_MARK: usize = 24;
const MOST_SHOWN_OF_ROW: usize = 400;

pub(crate) fn severity_of(severity: HssSeverity) -> ProblemSeverity {
    match severity {
        HssSeverity::Error => ProblemSeverity::Error,
        HssSeverity::Warning => ProblemSeverity::Warning,
        HssSeverity::Info => ProblemSeverity::Info,
    }
}

type Args<'a> = Vec<(&'static str, FluentValue<'a>)>;

fn said(i18n: &I18n, id: &str, args: Args<'_>) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(name, value);
    }
    i18n.format(id, &fluent)
}

/// `row` is that of the Line the problem names, counted from 1.
pub(crate) fn sentence(problem: &FileProblem, row: Option<usize>, i18n: &I18n) -> String {
    use HssDiagnosticKind::DuplicateGeneratorForLine;
    let (id, args) = match &problem.cause {
        FileProblemCause::Source(DuplicateGeneratorForLine { .. }) if row.is_some() => {
            let line = FluentValue::from(row.unwrap_or_default() as i64);
            ("hss-problem-two-effects-on-line", vec![("line", line)])
        }
        FileProblemCause::Source(kind) => source_sentence(kind),
        FileProblemCause::Include(file) => file_sentence(&file.path, &file.error),
        FileProblemCause::MissingFile(file) => file_sentence(&file.path, &file.error),
    };
    said(i18n, id, args)
}

fn source_sentence(kind: &HssDiagnosticKind) -> (&'static str, Args<'_>) {
    use HssDiagnosticKind as Kind;
    let one = |name, value: &str| vec![(name, FluentValue::from(value.to_owned()))];
    match kind {
        Kind::InvalidUtf8 => ("hss-problem-not-utf8", vec![]),
        Kind::InputTooLarge { .. }
        | Kind::BlockLimitExceeded { .. }
        | Kind::FieldLimitExceeded { .. }
        | Kind::BodyLineLimitExceeded { .. } => ("hss-problem-too-large", vec![]),
        Kind::MissingHeader | Kind::InvalidHeader => ("hss-problem-first-line", vec![]),
        Kind::UnsupportedVersion { .. } | Kind::UnsupportedEngine { .. } => {
            ("hss-problem-newer-version", vec![])
        }
        Kind::UnknownRequiredFeature { feature } => {
            ("hss-problem-unknown-feature", one("name", feature))
        }
        Kind::UnsupportedTextFormat { format } => ("hss-problem-text-format", one("name", format)),
        Kind::GitConflictMarker => ("hss-problem-git-conflict", vec![]),
        Kind::SyntaxError => ("hss-problem-syntax", vec![]),
        Kind::HeaderFlagNotAllowed { key } => ("hss-problem-needs-value", one("key", key)),
        Kind::HeaderBodyNotAllowed { key } => ("hss-problem-no-body", one("key", key)),
        Kind::InvalidId { raw } if raw.is_empty() => ("hss-problem-id-missing", vec![]),
        Kind::InvalidId { raw } => ("hss-problem-id", one("value", raw)),
        Kind::DuplicateId { original, .. } => ("hss-problem-same-id", one("id", original.as_str())),
        Kind::IncludeCrossFileDuplicateId {
            id,
            first_file,
            second_file,
        } => same_id_sentence(id.as_str(), first_file, second_file),
        Kind::DanglingReference { field, target } => {
            let mut args = one("key", field);
            args.extend(one("id", target.as_str()));
            ("hss-problem-no-such-id", args)
        }
        Kind::RepeatedKey { key } => ("hss-problem-repeated", one("key", key)),
        Kind::InvalidTime { raw } if raw.is_empty() => ("hss-problem-time-missing", vec![]),
        Kind::InvalidTime { raw } => ("hss-problem-time", one("value", raw)),
        Kind::NegativeTimeNotAllowed { raw } => ("hss-problem-negative-time", one("value", raw)),
        Kind::InvalidFieldValue { key, raw } if raw.is_empty() => {
            ("hss-problem-needs-value", one("key", key))
        }
        Kind::InvalidNumber { key, raw }
        | Kind::InvalidColour { key, raw }
        | Kind::InvalidFieldValue { key, raw } => {
            let mut args = one("key", key);
            args.extend(one("value", raw));
            ("hss-problem-value", args)
        }
        Kind::MissingRequiredField { key } => ("hss-problem-missing", one("key", key)),
        Kind::DuplicateStyle { name } => ("hss-problem-same-style", one("name", name)),
        Kind::DuplicatePlugin { plugin_id } => ("hss-problem-same-plugin", one("name", plugin_id)),
        Kind::DuplicateDefaultEdition => ("hss-problem-default-editions", vec![]),
        Kind::DuplicateGeneratorForLine { line_id } => {
            ("hss-problem-two-effects", one("id", line_id.as_str()))
        }
        Kind::ChapterParentCycle { .. } | Kind::InvalidChapterParent { .. } => {
            ("hss-problem-chapter-parent", vec![])
        }
        Kind::ChapterWithoutEndInOrderedEdition { .. } => ("hss-problem-chapter-end", vec![]),
        Kind::SyllableOrderDecreasing => ("hss-problem-syllable-order", vec![]),
        Kind::SyllablePastBlockEnd => ("hss-problem-syllable-end", vec![]),
        Kind::BodyEndsWithEmptyLine { key } => ("hss-problem-empty-end", one("key", key)),
        Kind::LineMissingText => ("hss-problem-no-text", vec![]),
        Kind::LineMultipleText | Kind::LineTextNotLast => ("hss-problem-text-last", vec![]),
        Kind::UnknownField { key: name }
        | Kind::UnknownFlag { flag: name }
        | Kind::UnknownBlockKind { kind: name } => ("hss-problem-unknown", one("name", name)),
        Kind::IncludeCycle { .. } => ("hss-problem-include-cycle", vec![]),
        Kind::IncludePlayResMismatch { .. } => ("hss-problem-playres", vec![]),
        Kind::IncludeChaptersDropped { .. } => ("hss-problem-chapters-dropped", vec![]),
        Kind::ChangeWithoutLine { .. } => ("hss-problem-change-without-line", vec![]),
        Kind::ScriptPathDoesNotFitAss { path } => ("hss-problem-script-path", one("file", path)),
        Kind::ScriptFoundByImport { path } => ("hss-problem-script-found", one("file", path)),
    }
}

/// Why a file that a `.hss` names can't be used. `path` is its name there.
fn file_sentence(path: &str, error: &IncludeError) -> (&'static str, Args<'static>) {
    let one = |name, value: &str| vec![(name, FluentValue::from(value.to_owned()))];
    let named = |id, held: &str| (id, one("file", if held.is_empty() { path } else { held }));
    match error {
        IncludeError::NotFound(file) => named("hss-problem-no-file", file),
        IncludeError::AbsolutePathNotAllowed(file) => named("hss-problem-full-path", file),
        IncludeError::OutsideProject(file) => named("hss-problem-outside", file),
        IncludeError::InvalidPath(file) => named("hss-problem-not-a-file", file),
        IncludeError::Io(_) if path.is_empty() => ("hss-problem-unreadable", vec![]),
        IncludeError::Io(_) => named("hss-problem-file-unreadable", path),
        IncludeError::UnreadableInclude { path, pos } => {
            let mut args = one("file", path);
            args.push(("row", FluentValue::from(pos.line as i64)));
            args.push(("column", FluentValue::from(pos.column as i64)));
            ("hss-problem-include-has-error", args)
        }
        IncludeError::Cycle(_) => ("hss-problem-include-cycle", vec![]),
        IncludeError::DepthLimitExceeded { .. }
        | IncludeError::FileLimitExceeded { .. }
        | IncludeError::ByteLimitExceeded { .. } => ("hss-problem-includes-too-large", vec![]),
        IncludeError::DuplicateId {
            id,
            first_file,
            second_file,
        } => same_id_sentence(id.as_str(), first_file, second_file),
    }
}

fn same_id_sentence(id: &str, first: &str, second: &str) -> (&'static str, Args<'static>) {
    let args = [("first", first), ("second", second), ("id", id)];
    let args = args.map(|(name, value)| (name, FluentValue::from(value.to_owned())));
    ("hss-problem-id-in-two-files", args.into())
}

/// Why a file that a `.hss` names can't be used, as one sentence.
pub fn file_text(error: &IncludeError, cx: &App) -> SharedString {
    let (id, args) = file_sentence("", error);
    with_app_i18n(cx, |i18n| said(i18n, id, args)).into()
}

/// What `kind` says is wrong, as one sentence.
pub fn diagnostic_text(kind: &HssDiagnosticKind, cx: &App) -> SharedString {
    let (id, args) = source_sentence(kind);
    with_app_i18n(cx, |i18n| said(i18n, id, args)).into()
}

/// Why a template, graph, effect or motion block made no Lines, as one sentence.
pub fn generator_text(why: &GeneratorFailure, cx: &App) -> SharedString {
    let one = |name, value: &str| vec![(name, FluentValue::from(value.to_owned()))];
    let (id, args) = match why {
        GeneratorFailure::NotSupported => ("hss-problem-cant-make-lines", vec![]),
        GeneratorFailure::LuaNotAllowed => ("hss-problem-lua-not-allowed", vec![]),
        GeneratorFailure::Stopped => ("hss-problem-lines-stopped", vec![]),
        GeneratorFailure::NoFrameTimes => ("hss-problem-no-frame-times", vec![]),
        GeneratorFailure::Field(field) => ("hss-problem-bad-field", one("field", field)),
        GeneratorFailure::Tool(id) => (*id, vec![]),
        GeneratorFailure::Script(text) => ("hss-problem-script", one("text", text)),
    };
    with_app_i18n(cx, |i18n| said(i18n, id, args)).into()
}

/// Why `kind` stopped or warned an export or compile, as one sentence.
pub fn problem_text(kind: &ProblemKind, cx: &App) -> SharedString {
    let text = |id| with_app_i18n(cx, |i18n| i18n.get(id).into_owned()).into();
    let with = |id, name, value: &str| {
        with_app_i18n(cx, |i18n| {
            said(i18n, id, vec![(name, FluentValue::from(value.to_owned()))])
        })
        .into()
    };
    match kind {
        ProblemKind::Source(kind) => diagnostic_text(kind, cx),
        ProblemKind::File(error) => file_text(error, cx),
        ProblemKind::FileChanged(file) => with("hss-problem-file-changed", "file", file),
        ProblemKind::Generator(why) => generator_text(why, cx),
        ProblemKind::FontNotFound(name) => with("hss-problem-font-not-found", "name", name),
        ProblemKind::VideoNotRead(name) => with("hss-problem-video-not-read", "video", name),
        ProblemKind::IncludesNotLoaded => text("hss-problem-unreadable"),
        ProblemKind::CannotCompile(reasons) => read_only_text(reasons, cx),
    }
}

/// Why a `.hss` is open read-only and can't compile, as one sentence.
pub fn read_only_text(reasons: &[ReadOnlyReason], cx: &App) -> SharedString {
    let text = |id| with_app_i18n(cx, |i18n| i18n.get(id).into_owned()).into();
    let with = |id, name, value: &str| {
        with_app_i18n(cx, |i18n| {
            said(i18n, id, vec![(name, FluentValue::from(value.to_owned()))])
        })
        .into()
    };
    match reasons.first() {
        Some(ReadOnlyReason::HigherVersion(_) | ReadOnlyReason::HigherEngine(_)) => {
            text("hss-problem-newer-version")
        }
        Some(ReadOnlyReason::UnknownRequiredFeature(name)) => {
            with("hss-problem-unknown-feature", "name", name)
        }
        Some(ReadOnlyReason::UnsupportedTextFormat(name)) => {
            with("hss-problem-text-format", "name", name)
        }
        Some(ReadOnlyReason::GitConflictMarkers) => text("hss-problem-git-conflict"),
        Some(ReadOnlyReason::ParseErrors) | None => text("hss-problem-unreadable"),
    }
}

/// "Row 214, column 11 · before line 7".
pub(crate) fn place_text(
    place: &FilePlace,
    nearest: Option<NearestLine>,
    document: &SubtitleDocument,
    i18n: &I18n,
) -> String {
    let mut text = said(
        i18n,
        "hss-problem-row-and-column",
        vec![
            ("row", FluentValue::from(place.row as i64)),
            ("column", FluentValue::from(place.column as i64)),
        ],
    );
    let nearest = nearest.and_then(|nearest| Some((nearest, document.row(nearest.line())? + 1)));
    if let Some((nearest, line)) = nearest {
        let id = match nearest {
            NearestLine::At(_) => "hss-problem-in-line",
            NearestLine::Before(_) => "hss-problem-before-line",
            NearestLine::After(_) => "hss-problem-after-line",
        };
        text.push_str(" · ");
        text.push_str(&said(
            i18n,
            id,
            vec![("line", FluentValue::from(line as i64))],
        ));
    }
    text
}

/// The part of `row` around `marked`, with where the mark is in it.
fn around_mark(row: &str, marked: Range<usize>) -> (String, Range<usize>) {
    let before = &row[..marked.start];
    let (lead, start) = match before.char_indices().rev().nth(SHOWN_BEFORE_MARK) {
        Some((cut, _)) => ("… ", cut),
        None => ("", 0),
    };
    let shown: String = row[start..].chars().take(MOST_SHOWN_OF_ROW).collect();
    let end = lead.len() + shown.len();
    let shift = |at: usize| (at - start + lead.len()).min(end);
    let mark = shift(marked.start)..shift(marked.end);
    (format!("{lead}{shown}"), mark)
}

/// The rows of the file around `place`, with what is wrong marked.
pub(crate) fn rows_view(
    problems: &FileProblems,
    place: &FilePlace,
    c: &ControlColours,
    cx: &App,
) -> impl IntoElement {
    let font = UiFont::current(cx);
    let size: Pixels = font.role_size(TypeRole::SMALL);
    let height = font.mono_text_line_height(size, cx) + px(2.0);
    let rows = problems.rows_around(place.row, ROWS_AROUND);
    let digits = rows.last().map_or(1, |(row, _)| row.to_string().len());
    let number_width = size * 0.62 * digits as f32;
    let mark = HighlightStyle {
        color: Some(rgba(c.danger).into()),
        underline: Some(gpui::UnderlineStyle {
            thickness: px(1.0),
            color: Some(rgba(c.danger).into()),
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    div()
        .id("problemsFileRows")
        .flex()
        .flex_col()
        .py(px(4.0))
        .bg(rgba(c.raised))
        .border_1()
        .border_color(rgba(c.line))
        .rounded(px(RADIUS))
        .overflow_hidden()
        .font_family(font.mono_family.clone())
        .text_size(size)
        .line_height(height)
        .children(rows.into_iter().map(|(row, text)| {
            let wrong = row == place.row;
            let text = if wrong {
                let (text, marked) = around_mark(&text, place.marked.clone());
                let marks = (!marked.is_empty()).then_some((marked, mark));
                StyledText::new(text).with_highlights(marks)
            } else {
                StyledText::new(text.chars().take(MOST_SHOWN_OF_ROW).collect::<String>())
            };
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(8.0))
                .px(px(6.0))
                .when(wrong, |row| row.bg(rgba(c.select)))
                .child(
                    div()
                        .flex_none()
                        .w(number_width)
                        .text_right()
                        .text_color(rgba(c.muted))
                        .child(row.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(text),
                )
        }))
}

/// Opens `file` in the system's program for plain text; a `.hss` itself opens in HikariSub.
pub(crate) fn open_in_text_editor(file: &Path) -> std::io::Result<()> {
    let mut command = text_editor()?;
    command
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(windows)]
fn text_editor() -> std::io::Result<Command> {
    Ok(Command::new("notepad.exe"))
}

#[cfg(target_os = "macos")]
fn text_editor() -> std::io::Result<Command> {
    let mut command = Command::new("open");
    command.arg("-t");
    Ok(command)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn text_editor() -> std::io::Result<Command> {
    let asked = with_host_libraries(Command::new("xdg-mime"))
        .args(["query", "default", "text/plain"])
        .output()?;
    let program = String::from_utf8_lossy(&asked.stdout).trim().to_owned();
    if program.is_empty() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let mut command = with_host_libraries(Command::new("gtk-launch"));
    command.arg(program);
    Ok(command)
}

/// The AppImage starts HikariSub with its own libraries; other programs need the system's.
#[cfg(not(any(windows, target_os = "macos")))]
fn with_host_libraries(mut command: Command) -> Command {
    const LIBRARIES: &str = "LD_LIBRARY_PATH";
    if let Some(host) = std::env::var_os("HIKARISUB_HOST_LIBRARY_PATH") {
        command.env_remove(LIBRARIES);
        if !host.is_empty() {
            command.env(LIBRARIES, host);
        }
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_far_into_a_row_is_shown_at_its_place() {
        let row = format!("{}wrong あと", "あ".repeat(60));
        let start = row.find("wrong").unwrap();
        let (shown, mark) = around_mark(&row, start..start + 5);
        assert_eq!(&shown[mark], "wrong");
        assert!(shown.chars().count() < row.chars().count());

        let (whole, mark) = around_mark("layer: many", 7..11);
        assert_eq!((whole.as_str(), &whole[mark]), ("layer: many", "many"));
    }
}
