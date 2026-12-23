use std::ops::Range;
use std::path::Path;
use std::process::{Command, Stdio};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Styled as _, StyledText, div, px,
};
use hikari_document::SubtitleDocument;
use hikari_hss::{CURRENT_VERSION, HssDiagnosticKind, HssSeverity, IncludeError};
use hikari_hss_session::{
    FilePlace, FileProblem, FileProblemCause, FileProblems, IncludeProblem, NearestLine,
};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::controls::{ControlColours, RADIUS, rgba};
use hikari_theme::{TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::problems::ProblemSeverity;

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

pub(crate) fn sentence(problem: &FileProblem, i18n: &I18n) -> String {
    let (id, args) = match &problem.cause {
        FileProblemCause::Source(kind) => source_sentence(kind),
        FileProblemCause::Include(IncludeProblem::NoResolver) => {
            ("hss-problem-includes-not-read", vec![])
        }
        FileProblemCause::Include(IncludeProblem::Failed(error)) => named_file_sentence("", error),
        FileProblemCause::MissingFile(file) => named_file_sentence(&file.path, &file.error),
    };
    said(i18n, id, args)
}

fn source_sentence(kind: &HssDiagnosticKind) -> (&'static str, Args<'_>) {
    use HssDiagnosticKind as Kind;
    let text = |value: &'_ str| FluentValue::from(value.to_owned());
    let number = |value: usize| FluentValue::from(value as i64);
    match kind {
        Kind::InvalidUtf8 => ("hss-problem-not-utf-8", vec![]),
        Kind::InputTooLarge { limit, .. } => (
            "hss-problem-file-too-large",
            vec![("limit", number(limit >> 20))],
        ),
        Kind::BlockLimitExceeded { limit } => (
            "hss-problem-too-many-blocks",
            vec![("limit", number(*limit))],
        ),
        Kind::FieldLimitExceeded { limit } => (
            "hss-problem-too-many-fields",
            vec![("limit", number(*limit))],
        ),
        Kind::BodyLineLimitExceeded { limit } => {
            ("hss-problem-too-many-rows", vec![("limit", number(*limit))])
        }
        Kind::MissingHeader => (
            "hss-problem-no-first-row",
            vec![(
                "first",
                text(&format!("HikariSub Source {CURRENT_VERSION}")),
            )],
        ),
        Kind::InvalidHeader => ("hss-problem-no-version", vec![]),
        Kind::UnsupportedVersion { .. } | Kind::UnsupportedEngine { .. } => {
            ("hss-problem-newer-version", vec![])
        }
        Kind::UnknownRequiredFeature { feature } => (
            "hss-problem-unknown-feature",
            vec![("feature", text(feature))],
        ),
        Kind::UnsupportedTextFormat { format } => (
            "hss-problem-unknown-text-format",
            vec![("format", text(format))],
        ),
        Kind::GitConflictMarker => ("hss-problem-conflict-marker", vec![]),
        Kind::SyntaxError => ("hss-problem-unreadable-row", vec![]),
        Kind::HeaderFlagNotAllowed { key } => {
            ("hss-problem-value-missing", vec![("key", text(key))])
        }
        Kind::HeaderBodyNotAllowed { key } => {
            ("hss-problem-value-on-next-row", vec![("key", text(key))])
        }
        Kind::InvalidId { raw } if raw.is_empty() => ("hss-problem-id-missing", vec![]),
        Kind::InvalidId { raw } => ("hss-problem-not-an-id", vec![("value", text(raw))]),
        Kind::DuplicateId { original, .. } => (
            "hss-problem-id-used-twice",
            vec![("id", text(original.as_str()))],
        ),
        Kind::DanglingReference { field, target } => (
            "hss-problem-names-nothing",
            vec![("key", text(field)), ("id", text(target.as_str()))],
        ),
        Kind::RepeatedKey { key } => ("hss-problem-key-twice", vec![("key", text(key))]),
        Kind::InvalidTime { raw } if raw.is_empty() => ("hss-problem-time-missing", vec![]),
        Kind::InvalidTime { raw } => ("hss-problem-not-a-time", vec![("value", text(raw))]),
        Kind::NegativeTimeNotAllowed { raw } => {
            ("hss-problem-time-below-zero", vec![("value", text(raw))])
        }
        Kind::InvalidNumber { key, raw } => (
            "hss-problem-not-a-number",
            vec![("key", text(key)), ("value", text(raw))],
        ),
        Kind::InvalidColour { raw, .. } => ("hss-problem-not-a-colour", vec![("value", text(raw))]),
        Kind::InvalidFieldValue { key, raw } if raw.is_empty() => {
            ("hss-problem-value-missing", vec![("key", text(key))])
        }
        Kind::InvalidFieldValue { key, raw } => (
            "hss-problem-wrong-value",
            vec![("key", text(key)), ("value", text(raw))],
        ),
        Kind::MissingRequiredField { key } => ("hss-problem-key-missing", vec![("key", text(key))]),
        Kind::DuplicateStyle { name } => ("hss-problem-style-twice", vec![("name", text(name))]),
        Kind::DuplicatePlugin { plugin_id } => {
            ("hss-problem-plugin-twice", vec![("name", text(plugin_id))])
        }
        Kind::DuplicateDefaultEdition => ("hss-problem-two-default-editions", vec![]),
        Kind::DuplicateGeneratorForLine { line_id } => (
            "hss-problem-two-effects-for-line",
            vec![("id", text(line_id.as_str()))],
        ),
        Kind::ChapterParentCycle { .. } => ("hss-problem-chapter-in-itself", vec![]),
        Kind::InvalidChapterParent { target, .. } => (
            "hss-problem-chapter-parent-missing",
            vec![("id", text(target.as_str()))],
        ),
        Kind::SyllableOrderDecreasing => ("hss-problem-syllable-too-early", vec![]),
        Kind::SyllablePastBlockEnd => ("hss-problem-syllable-after-end", vec![]),
        Kind::BodyEndsWithEmptyLine { key } => {
            ("hss-problem-ends-with-empty-row", vec![("key", text(key))])
        }
        Kind::LineMissingText => ("hss-problem-line-without-text", vec![]),
        Kind::LineMultipleText => ("hss-problem-line-text-twice", vec![]),
        Kind::LineTextNotLast => ("hss-problem-line-text-not-last", vec![]),
        Kind::UnknownField { key }
        | Kind::UnknownFlag { flag: key }
        | Kind::UnknownBlockKind { kind: key } => {
            ("hss-problem-unknown-part", vec![("name", text(key))])
        }
        Kind::IncludeCycle { chain } => (
            "hss-problem-include-cycle",
            vec![("files", text(&chain.join(" → ")))],
        ),
        Kind::IncludeCrossFileDuplicateId {
            id,
            first_file,
            second_file,
        } => (
            "hss-problem-include-same-id",
            vec![
                ("first", text(first_file)),
                ("second", text(second_file)),
                ("id", text(id.as_str())),
            ],
        ),
        Kind::IncludePlayResMismatch { file } => {
            ("hss-problem-include-resolution", vec![("file", text(file))])
        }
        Kind::IncludeChaptersDropped { file } => {
            ("hss-problem-include-chapters", vec![("file", text(file))])
        }
        Kind::ScriptPathDoesNotFitAss { path } => {
            ("hss-problem-script-not-in-ass", vec![("file", text(path))])
        }
        Kind::ScriptFoundByImport { path } => {
            ("hss-problem-script-found", vec![("file", text(path))])
        }
    }
}

fn named_file_sentence<'a>(path: &str, error: &IncludeError) -> (&'static str, Args<'a>) {
    let file = |path: &str| vec![("file", FluentValue::from(path.to_owned()))];
    match error {
        IncludeError::NotFound(path) => ("hss-problem-file-not-found", file(path)),
        IncludeError::OutsideProject(path) | IncludeError::AbsolutePathNotAllowed(path) => {
            ("hss-problem-file-outside-project", file(path))
        }
        IncludeError::InvalidPath(path) => ("hss-problem-file-unreadable", file(path)),
        IncludeError::Io(_) if path.is_empty() => ("hss-problem-include-unreadable", vec![]),
        IncludeError::Io(_) => ("hss-problem-file-unreadable", file(path)),
        IncludeError::Cycle(chain) => (
            "hss-problem-include-cycle",
            vec![("files", FluentValue::from(chain.join(" → ")))],
        ),
        IncludeError::DepthLimitExceeded { .. }
        | IncludeError::FileLimitExceeded { .. }
        | IncludeError::ByteLimitExceeded { .. } => ("hss-problem-includes-too-large", vec![]),
        IncludeError::UnreadableInclude { path, pos } => {
            let mut args = file(path);
            args.push(("row", FluentValue::from(pos.line as i64)));
            args.push(("column", FluentValue::from(pos.column as i64)));
            ("hss-problem-include-has-error", args)
        }
        IncludeError::DuplicateId {
            id,
            first_file,
            second_file,
        } => (
            "hss-problem-include-same-id",
            vec![
                ("first", FluentValue::from(first_file.clone())),
                ("second", FluentValue::from(second_file.clone())),
                ("id", FluentValue::from(id.as_str().to_owned())),
            ],
        ),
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
