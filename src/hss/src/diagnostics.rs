use crate::id::HssId;

/// 1-based line and column position alongside the 0-based byte offset in the input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HssPosition {
    pub line: usize,
    pub column: usize,
    pub byte_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HssSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssDiagnosticKind {
    InvalidUtf8,
    InputTooLarge {
        limit: usize,
        actual: usize,
    },
    BlockLimitExceeded {
        limit: usize,
    },
    FieldLimitExceeded {
        limit: usize,
    },
    BodyLineLimitExceeded {
        limit: usize,
    },
    MissingHeader,
    InvalidHeader,
    UnsupportedVersion {
        found: u32,
    },
    UnsupportedEngine {
        found: u32,
        max_supported: u32,
    },
    UnknownRequiredFeature {
        feature: String,
    },
    UnsupportedTextFormat {
        format: String,
    },
    GitConflictMarker,
    SyntaxError,
    HeaderFlagNotAllowed {
        key: String,
    },
    HeaderBodyNotAllowed {
        key: String,
    },
    InvalidId {
        raw: String,
    },
    DuplicateId {
        original: HssId,
        reassigned: HssId,
    },
    DanglingReference {
        field: String,
        target: HssId,
    },
    RepeatedKey {
        key: String,
    },
    InvalidTime {
        raw: String,
    },
    NegativeTimeNotAllowed {
        raw: String,
    },
    InvalidNumber {
        key: String,
        raw: String,
    },
    InvalidColour {
        key: String,
        raw: String,
    },
    InvalidFieldValue {
        key: String,
        raw: String,
    },
    MissingRequiredField {
        key: String,
    },
    DuplicateStyle {
        name: String,
    },
    DuplicatePlugin {
        plugin_id: String,
    },
    DuplicateDefaultEdition,
    DuplicateGeneratorForLine {
        line_id: HssId,
    },
    ChapterParentCycle {
        chapter_id: HssId,
    },
    InvalidChapterParent {
        chapter_id: HssId,
        target: HssId,
    },
    ChapterWithoutEndInOrderedEdition {
        chapter_id: HssId,
    },
    SyllableOrderDecreasing,
    SyllablePastBlockEnd,
    BodyEndsWithEmptyLine {
        key: String,
    },
    LineMissingText,
    LineMultipleText,
    LineTextNotLast,
    UnknownField {
        key: String,
    },
    UnknownFlag {
        flag: String,
    },
    UnknownBlockKind {
        kind: String,
    },
    IncludeCycle {
        chain: Vec<String>,
    },
    IncludeCrossFileDuplicateId {
        id: HssId,
        first_file: String,
        second_file: String,
    },
    IncludePlayResMismatch {
        file: String,
    },
    IncludeChaptersDropped {
        file: String,
    },
    /// The generated Line that the user changed isn't made any more.
    ChangeWithoutLine {
        change: HssId,
        source: HssId,
    },
    /// An `automation:` path that an ASS can't hold, left out of the compiled one.
    ScriptPathDoesNotFitAss {
        path: String,
    },
    /// A script the `.ass` named without saying where it is, so it wasn't found until the import took it as beside the file.
    ScriptFoundByImport {
        path: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HssDiagnostic {
    pub severity: HssSeverity,
    pub kind: HssDiagnosticKind,
    pub pos: HssPosition,
    pub excerpt: String,
}

/// Reasons a `.hss` document must open read-only and refuse compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOnlyReason {
    HigherVersion(u32),
    HigherEngine(u32),
    UnknownRequiredFeature(String),
    UnsupportedTextFormat(String),
    ParseErrors,
    GitConflictMarkers,
}
