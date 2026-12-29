use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use hikari_ass::ass_time_text;
use hikari_document::{Selection, SubtitleDocument, group_depth, group_memberships};
use hikari_hss::{GeneratedAssLine, SyllableText, TimedKaraoke};
use hikari_subtitle::{
    DocumentTime, GroupMarker, Line, LineDetails, LineId, LineVisibility, Record, SectionKind,
    SharedLine, SubtitleFormat,
};

use crate::filtering::{HiddenBlockKind, is_filtered};
use crate::made_rows::{MadeRow, MadeRows, MadeRun, ShownRow};
use crate::source_rows::{SourceKind, SourceRow, SourceRows, StripSyllable};
use crate::tags::{GridTagsMode, MadeText, format_grid_text, made_text};
use crate::timebase::LegacyTimebase;
use hikari_line_measures::{MeasureOptions, legacy_cps, measure_line};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum GridColumn {
    Number = 0,
    Layer = 1,
    Start = 2,
    End = 3,
    Style = 4,
    Actor = 5,
    Speaker = 6,
    MarginLeft = 7,
    MarginRight = 8,
    MarginVertical = 9,
    Effect = 10,
    Status = 11,
    Cps = 12,
    Wraps = 13,
    Text = 14,
    Translation = 15,
}

impl GridColumn {
    pub const COUNT: usize = 16;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Number,
        Self::Layer,
        Self::Start,
        Self::End,
        Self::Style,
        Self::Actor,
        Self::Speaker,
        Self::MarginLeft,
        Self::MarginRight,
        Self::MarginVertical,
        Self::Effect,
        Self::Status,
        Self::Cps,
        Self::Wraps,
        Self::Text,
        Self::Translation,
    ];

    pub const fn hide_bit(self) -> u32 {
        match self {
            Self::Layer => 1,
            Self::Start => 2,
            Self::End => 4,
            Self::Style => 8,
            Self::Actor => 16,
            Self::MarginLeft => 32,
            Self::MarginRight => 64,
            Self::MarginVertical => 128,
            Self::Effect => 256,
            Self::Cps => 512,
            Self::Wraps => 8192,
            Self::Speaker => 1 << 16,
            Self::Status => 1 << 17,
            Self::Number | Self::Text | Self::Translation => 0,
        }
    }
}

const AUTO_HIDE_BITS: u32 = GridColumn::Layer.hide_bit()
    | GridColumn::Actor.hide_bit()
    | GridColumn::MarginLeft.hide_bit()
    | GridColumn::MarginRight.hide_bit()
    | GridColumn::MarginVertical.hide_bit()
    | GridColumn::Effect.hide_bit();

const HSS_COLUMN_BITS: u32 = GridColumn::Speaker.hide_bit() | GridColumn::Status.hide_bit();

/// Typed row classification shared by `.ass` and `.hss` Grid + minimap (#1667).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RowKind {
    #[default]
    Dialogue,
    Comment,
    GroupHeader,
    FoldedRun,
    GeneratedLine,
    KaraokeBlock,
    IncludedLine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingLimits {
    pub cps_warning: i32,
    pub cps_error: i32,
    pub line_length: usize,
    pub max_lines: usize,
}

impl Default for ReadingLimits {
    fn default() -> Self {
        Self {
            cps_warning: 15,
            cps_error: 30,
            line_length: 43,
            max_lines: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScriptReadingLimits {
    pub cps_warning: Option<i32>,
    pub cps_error: Option<i32>,
    pub line_length: Option<usize>,
    pub max_lines: Option<usize>,
}

impl ScriptReadingLimits {
    pub fn over(self, profile: ReadingLimits) -> ReadingLimits {
        ReadingLimits {
            cps_warning: self.cps_warning.unwrap_or(profile.cps_warning),
            cps_error: self.cps_error.unwrap_or(profile.cps_error),
            line_length: self.line_length.unwrap_or(profile.line_length),
            max_lines: self.max_lines.unwrap_or(profile.max_lines),
        }
    }
}

pub fn cps_severity(limits: ReadingLimits, cps: i32) -> f64 {
    let from = limits.cps_warning;
    let to = from.max(limits.cps_error);
    if cps <= from {
        return 0.0;
    }
    ((cps - from + 1) as f64 / (to - from + 1) as f64).min(1.0)
}

fn parse_positive_i32(bytes: Option<&[u8]>) -> Option<i32> {
    let s = std::str::from_utf8(bytes?).ok()?.trim();
    let v = s.parse::<i32>().ok()?;
    (v > 0).then_some(v)
}

pub fn script_reading_limits(doc: &SubtitleDocument) -> ScriptReadingLimits {
    ScriptReadingLimits {
        cps_warning: parse_positive_i32(doc.script_info(b"Hikari CPS Warning")),
        cps_error: parse_positive_i32(doc.script_info(b"Hikari CPS Error")),
        line_length: parse_positive_i32(doc.script_info(b"Hikari Line Length")).map(|v| v as usize),
        max_lines: parse_positive_i32(doc.script_info(b"Hikari Max Lines")).map(|v| v as usize),
    }
}

pub mod line_state {
    pub const CHANGED: u32 = 1;
    pub const SAVED: u32 = 2;
    pub const UNCONFIRMED: u32 = 4;
    pub const BOOKMARKED: u32 = 8;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelSlot {
    Normal = 0,
    Modified = 1,
    Saved = 2,
    Doubtful = 3,
}

pub fn label_slot(state: u32) -> LabelSlot {
    match state {
        0 => LabelSlot::Normal,
        1 => LabelSlot::Modified,
        2 => LabelSlot::Saved,
        _ => LabelSlot::Doubtful,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ComparisonKind {
    #[default]
    None,
    Match,
    Mismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineComparison {
    pub matched_row: Option<usize>,
    pub differences: bool,
    pub marks: Vec<i32>,
}

impl Default for LineComparison {
    fn default() -> Self {
        Self {
            matched_row: None,
            differences: true,
            marks: Vec::new(),
        }
    }
}

impl LineComparison {
    pub fn mismatch(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn is_match(&self) -> bool {
        !self.differences
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionChange {
    pub active_moved: bool,
    pub changed_runs: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftChange {
    pub changed_rows: Vec<usize>,
    pub empty_columns_changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldState {
    NotRunFirst,
    Folded,
    Unfolded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentMisspell {
    pub line: LineId,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MarkColour {
    #[default]
    Accent,
    Success,
    Warning,
    Danger,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowMarkKind {
    /// A problem, or the mark of a plugin or a review.
    Noted,
    /// The row is new or different since the version it is compared with.
    Changed,
    RemovedAbove,
    RemovedBelow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowMark {
    pub kind: RowMarkKind,
    pub colour: MarkColour,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewState {
    None,
    Waiting,
    EditedSince,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewMark {
    pub edited_since: bool,
    pub before: Option<Line>,
}

/// Whether the original's formatting is not all placed in a line's translation yet.
pub type UnplacedRunsFn = Box<dyn Fn(&Line) -> bool + Send + Sync>;
/// Builds the check for one document, or `None` when its lines get no marks.
pub type UnplacedRunsRule = fn(&SubtitleDocument) -> Option<UnplacedRunsFn>;
pub type SpellMarksFn =
    Box<dyn Fn(&str, SubtitleFormat, Option<usize>) -> Vec<(usize, usize)> + Send + Sync>;

#[derive(Debug, Clone, Default)]
struct CachedMeasures {
    generation: u64,
    cps: String,
    wraps: String,
    cps_severity: f64,
    bad_wraps: bool,
}

#[derive(Debug, Clone, Default)]
struct CachedShownText {
    generation: u64,
    text: String,
}

#[derive(Debug, Clone, Default)]
struct CachedSpellMarks {
    generation: u64,
    marks: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Default)]
struct CachedAddedWords {
    generation: u64,
    words: Vec<Range<usize>>,
}

/// UTF-16 ranges of the second text that the first one doesn't have.
pub type AddedWordsFn = fn(&[u16], &[u16]) -> Vec<Range<usize>>;

#[derive(Debug, Clone)]
struct Row {
    line: SharedLine,
    block_mark: HiddenBlockKind,
    group_closed: bool,
    group_member_count: usize,
    group_time_span: Option<(DocumentTime, DocumentTime)>,
    comparison: ComparisonKind,
    comparison_marks: Vec<(i32, i32)>,
    state: u32,
    run_index: Option<usize>,
    review: Option<ReviewMark>,
    measures: RefCell<Option<CachedMeasures>>,
    shown_text: RefCell<Option<CachedShownText>>,
    spell_marks: RefCell<Option<CachedSpellMarks>>,
    added_words: RefCell<Option<CachedAddedWords>>,
    unplaced_runs: Cell<Option<bool>>,
}

impl Row {
    fn new(line: SharedLine, state: u32) -> Self {
        Self {
            line,
            block_mark: HiddenBlockKind::None,
            group_closed: false,
            group_member_count: 0,
            group_time_span: None,
            comparison: ComparisonKind::None,
            comparison_marks: Vec::new(),
            state,
            run_index: None,
            review: None,
            measures: RefCell::new(None),
            shown_text: RefCell::new(None),
            spell_marks: RefCell::new(None),
            added_words: RefCell::new(None),
            unplaced_runs: Cell::new(None),
        }
    }

    fn invalidate_caches(&self) {
        *self.measures.borrow_mut() = None;
        *self.shown_text.borrow_mut() = None;
        *self.spell_marks.borrow_mut() = None;
        *self.added_words.borrow_mut() = None;
        self.unplaced_runs.set(None);
    }
}

#[derive(Debug, Clone)]
pub struct GeneratedRun {
    pub first: usize,
    pub count: usize,
    pub earliest: usize,
    pub latest: usize,
    pub block_row: usize,
    pub styles: String,
    pub effects: String,
}

fn select_like(selection: &mut Selection, first: LineId, rest: &[LineId]) {
    if selection.selected.contains(&first) {
        selection.selected.extend(rest);
    } else {
        for id in rest {
            selection.selected.remove(id);
        }
    }
}

fn is_graph_name(name: &[u8]) -> bool {
    let is_karaoke = [b"karaoke", b"Karaoke"]
        .iter()
        .any(|word| memchr::memmem::find(name, *word).is_some());
    !name.is_empty()
        && !name.starts_with(b" ")
        && !name.ends_with(b" ")
        && !name.ends_with(b".")
        && !is_karaoke
        && !name
            .iter()
            .any(|b| b.is_ascii_control() || b",/\\:*?\"<>|".contains(b))
}

pub fn is_foldable_generated_line(line: &Line) -> bool {
    if line.comment {
        return false;
    }
    line.effect.as_slice() == b"fx"
        || line.effect.as_slice() == b"Effector [fx]"
        || line.effect.strip_prefix(b"fx ").is_some_and(is_graph_name)
}

fn blank_bytes(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == b' ' || b == b'\t')
}

fn empty_columns_of(line: &Line) -> u32 {
    let mut bits = 0u32;
    if line.layer.value == 0 {
        bits |= GridColumn::Layer.hide_bit();
    }
    if blank_bytes(&line.actor) {
        bits |= GridColumn::Actor.hide_bit();
    }
    if line.margin_left.value == 0 {
        bits |= GridColumn::MarginLeft.hide_bit();
    }
    if line.margin_right.value == 0 {
        bits |= GridColumn::MarginRight.hide_bit();
    }
    if line.margin_vertical.value == 0 {
        bits |= GridColumn::MarginVertical.hide_bit();
    }
    if blank_bytes(&line.effect) {
        bits |= GridColumn::Effect.hide_bit();
    }
    if line.details.speaker.is_none() {
        bits |= GridColumn::Speaker.hide_bit();
    }
    if line.details.status.is_none() {
        bits |= GridColumn::Status.hide_bit();
    }
    bits
}

fn format_legacy_time(ms: i64, frame: Option<i64>, format: SubtitleFormat) -> String {
    match format {
        SubtitleFormat::Srt => {
            let h = ms / 3_600_000;
            let m = (ms / 60_000) % 60;
            let s = (ms / 1_000) % 60;
            let f = ms % 1_000;
            format!("{h:02}:{m:02}:{s:02},{f:03}")
        }
        SubtitleFormat::TmPlayer => {
            let h = ms / 3_600_000;
            let m = (ms / 60_000) % 60;
            let s = (ms / 1_000) % 60;
            format!("{h:02}:{m:02}:{s:02}")
        }
        SubtitleFormat::MicroDvd => frame.unwrap_or(0).to_string(),
        SubtitleFormat::Mpl2 => (((ms as f32) * (10.0_f32 / 1000.0_f32)).ceil() as i64).to_string(),
        _ => ass_time_text(ms),
    }
}

fn swap_tags_str(text: &str, format: SubtitleFormat, swap: &str) -> String {
    if format == SubtitleFormat::Srt {
        let mut out = String::with_capacity(text.len());
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            let Some(open_rel) = memchr::memchr(b'<', &bytes[i..]) else {
                out.push_str(&text[i..]);
                break;
            };
            let open = i + open_rel;
            let limit = memchr::memchr(b'<', &bytes[open + 1..])
                .map_or(bytes.len(), |next_open| open + 1 + next_open);
            let Some(close_rel) = memchr::memrchr(b'>', &bytes[open + 1..limit]) else {
                out.push_str(&text[i..limit]);
                i = limit;
                continue;
            };
            let close = open + 1 + close_rel;
            out.push_str(&text[i..open]);
            if swap.contains('&') {
                let matched = &text[open..=close];
                for ch in swap.chars() {
                    if ch == '&' {
                        out.push_str(matched);
                    } else {
                        out.push(ch);
                    }
                }
            } else {
                out.push_str(swap);
            }
            i = close + 1;
        }
        return out;
    }
    let (formatted, _) = format_grid_text(
        text,
        if swap.is_empty() {
            GridTagsMode::Hide
        } else {
            GridTagsMode::ReplaceWithSymbol
        },
        swap,
    );
    formatted
}

fn line_state_of(line: &Line, saved: &HashSet<u64>) -> u32 {
    let mut state = match line.change_version {
        0 => 0,
        version if saved.contains(&version) => line_state::SAVED,
        _ => line_state::CHANGED,
    };
    if line.unconfirmed {
        state |= line_state::UNCONFIRMED;
    }
    if line.bookmark {
        state |= line_state::BOOKMARKED;
    }
    state
}

fn minimap_marks(line: &Line) -> (DocumentTime, DocumentTime, bool, bool) {
    (
        line.start.value,
        line.end.value,
        line.comment,
        line.bookmark,
    )
}

fn strip_text(syllables: &[StripSyllable]) -> String {
    let mut text = String::new();
    for syllable in syllables {
        text.push_str(&syllable.text);
        if syllable.word_break_after && !text.ends_with(' ') {
            text.push(' ');
        }
    }
    text.truncate(text.trim_end().len());
    text
}

fn compared_text(line: &Line, translation_mode: bool) -> &[u8] {
    if translation_mode && !line.translation().is_empty() {
        line.translation()
    } else {
        &line.text
    }
}

/// What the shown Lines of a `.hss` have, so the Grid makes room for it.
#[derive(Debug, Clone, Copy, Default)]
struct SourceUse {
    notes: bool,
    glyphs: bool,
}

impl SourceUse {
    fn add(&mut self, source: &SourceRow) {
        self.notes |= !source.open_notes.is_empty();
        self.glyphs |= source.tool.is_some() || matches!(source.kind, Some(SourceKind::Karaoke(_)));
    }
}

/// Pure-Rust Grid table model with O(1) lazy invalidation and chunk-level incremental document updates.
pub struct LineTableModel {
    rows: Vec<Row>,
    row_by_id: HashMap<LineId, usize>,
    prev_doc: Option<SubtitleDocument>,
    draft: Option<Row>,
    draft_row: Option<usize>,
    draft_source: Option<SourceRow>,
    selection: Selection,
    anchor: Option<LineId>,
    format: SubtitleFormat,
    profile_limits: ReadingLimits,
    script_limits: ScriptReadingLimits,
    limits: ReadingLimits,
    all_chars_for_cps: bool,
    all_chars_for_wraps: bool,
    translation_mode: bool,
    translated_lines: usize,
    translatable_lines: usize,
    show_original: bool,
    run_marks: Option<UnplacedRunsRule>,
    unplaced_runs: Option<UnplacedRunsFn>,
    filtered: bool,
    source_rows: Option<SourceRows>,
    source_use: SourceUse,
    karaoke_blocks: HashMap<usize, usize>,
    karaoke_parts: HashMap<usize, usize>,
    unfolded_blocks: HashSet<LineId>,
    runs: Vec<GeneratedRun>,
    fold_generated: bool,
    unfolded: HashSet<LineId>,
    qc_marks: HashMap<LineId, Vec<String>>,
    qc_current: Option<LineId>,
    current_misspell: Option<CurrentMisspell>,
    row_marks: HashMap<LineId, Vec<RowMark>>,
    on_frame: HashSet<LineId>,
    header_block: HiddenBlockKind,
    hidden_columns: u32,
    auto_hide: bool,
    empty_columns: u32,
    frames: Option<LegacyTimebase>,
    tags_mode: GridTagsMode,
    tag_swap: String,
    saved_versions: Arc<HashSet<u64>>,
    spelling: Option<SpellMarksFn>,
    has_comparison: bool,
    measures_gen: u64,
    shown_text_gen: u64,
    spell_gen: u64,
    run_marks_gen: u64,
    selection_gen: u64,
    structure_gen: u64,
    content_gen: u64,
    draft_gen: u64,
    minimap_gen: u64,
    minimap_marks_gen: u64,
    last_updated_rows: Vec<usize>,
}

impl Default for LineTableModel {
    fn default() -> Self {
        Self::new()
    }
}

impl LineTableModel {
    pub fn new() -> Self {
        Self {
            rows: Vec::new(),
            row_by_id: HashMap::new(),
            prev_doc: None,
            draft: None,
            draft_row: None,
            draft_source: None,
            selection: Selection::default(),
            anchor: None,
            format: SubtitleFormat::Ass,
            profile_limits: ReadingLimits::default(),
            script_limits: ScriptReadingLimits::default(),
            limits: ReadingLimits::default(),
            all_chars_for_cps: false,
            all_chars_for_wraps: false,
            translation_mode: false,
            translated_lines: 0,
            translatable_lines: 0,
            show_original: false,
            run_marks: None,
            unplaced_runs: None,
            filtered: false,
            source_rows: None,
            source_use: SourceUse::default(),
            karaoke_blocks: HashMap::new(),
            karaoke_parts: HashMap::new(),
            unfolded_blocks: HashSet::new(),
            runs: Vec::new(),
            fold_generated: false,
            unfolded: HashSet::new(),
            qc_marks: HashMap::new(),
            qc_current: None,
            current_misspell: None,
            row_marks: HashMap::new(),
            on_frame: HashSet::new(),
            header_block: HiddenBlockKind::None,
            hidden_columns: 0,
            auto_hide: false,
            empty_columns: 0,
            frames: None,
            tags_mode: GridTagsMode::Show,
            tag_swap: String::new(),
            saved_versions: Arc::default(),
            spelling: None,
            has_comparison: false,
            measures_gen: 1,
            shown_text_gen: 1,
            spell_gen: 1,
            run_marks_gen: 1,
            selection_gen: 1,
            structure_gen: 1,
            content_gen: 1,
            draft_gen: 1,
            minimap_gen: 1,
            minimap_marks_gen: 1,
            last_updated_rows: Vec::new(),
        }
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn column_count(&self) -> usize {
        GridColumn::COUNT
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    pub fn anchor(&self) -> Option<LineId> {
        self.anchor
    }

    pub fn selection_generation(&self) -> u64 {
        self.selection_gen
    }

    pub fn structure_generation(&self) -> u64 {
        self.structure_gen
    }

    pub fn content_generation(&self) -> u64 {
        self.content_gen
    }

    pub fn draft_generation(&self) -> u64 {
        self.draft_gen
    }

    pub fn minimap_generation(&self) -> u64 {
        self.minimap_gen
    }

    /// Changes when a line's times, comment, bookmark, notes or row marks do, but not for an edit of its text.
    pub fn minimap_marks_generation(&self) -> u64 {
        self.minimap_marks_gen
    }

    pub fn last_updated_rows(&self) -> &[usize] {
        &self.last_updated_rows
    }

    pub fn run_marks_generation(&self) -> u64 {
        self.run_marks_gen
    }

    /// Takes [`DocumentSession::saved_versions`](hikari_document::DocumentSession::saved_versions). Goes over the rows
    /// only when it is another set.
    pub fn set_saved_versions(&mut self, saved: &Arc<HashSet<u64>>) {
        if Arc::ptr_eq(&self.saved_versions, saved) {
            return;
        }
        self.saved_versions = saved.clone();
        for row in &mut self.rows {
            row.state = line_state_of(&row.line, saved);
        }
    }

    /// Drops the document and its marks but keeps the spelling source and the theme's colours.
    pub fn clear_document(&mut self) {
        *self = Self {
            spelling: self.spelling.take(),
            run_marks: self.run_marks,
            ..Self::new()
        };
    }

    pub fn set_spelling(&mut self, f: SpellMarksFn) {
        self.spelling = Some(f);
        self.spell_gen += 1;
    }

    pub fn set_tags_mode(&mut self, mode: GridTagsMode, swap: impl Into<String>) -> bool {
        let swap = swap.into();
        if self.tags_mode == mode && self.tag_swap == swap {
            return false;
        }
        self.tags_mode = mode;
        self.tag_swap = swap;
        self.shown_text_gen += 1;
        self.spell_gen += 1;
        true
    }

    pub fn tags_mode(&self) -> GridTagsMode {
        self.tags_mode
    }

    pub fn header_text(&self, col: GridColumn) -> &'static str {
        match col {
            GridColumn::Number => "#",
            GridColumn::Layer => "L.",
            GridColumn::Start => "Start",
            GridColumn::End => "End",
            GridColumn::Style => "Style",
            GridColumn::Actor => "Actor",
            GridColumn::Speaker => "Speaker",
            GridColumn::MarginLeft => "Left",
            GridColumn::MarginRight => "Right",
            GridColumn::MarginVertical => "Vert.",
            GridColumn::Effect => "Effect",
            GridColumn::Status => "Status",
            GridColumn::Cps => "CPS",
            GridColumn::Wraps => "Wraps",
            GridColumn::Text => {
                if self.show_original && self.translation_mode {
                    "Original text"
                } else {
                    "Text"
                }
            }
            GridColumn::Translation => "Translation",
        }
    }

    pub fn header_tooltip(&self, col: GridColumn) -> Option<&'static str> {
        match col {
            GridColumn::Layer => Some("Layer"),
            GridColumn::MarginLeft => Some("Left margin"),
            GridColumn::MarginRight => Some("Right margin"),
            GridColumn::MarginVertical => Some("Vertical margin"),
            GridColumn::Cps => Some("Characters per second"),
            GridColumn::Wraps => Some("Line wraps"),
            _ => None,
        }
    }

    fn tags_swapped(&self) -> bool {
        self.tags_mode != GridTagsMode::Show && !self.translation_mode
    }

    fn effective_tag_swap(&self) -> &str {
        if self.tags_mode == GridTagsMode::Hide {
            ""
        } else {
            &self.tag_swap
        }
    }

    pub fn set_reading_limits(&mut self, profile: ReadingLimits) -> bool {
        self.profile_limits = profile;
        let next = self.script_limits.over(profile);
        if next == self.limits {
            return false;
        }
        self.limits = next;
        self.measures_gen += 1;
        true
    }

    pub fn reading_limits(&self) -> ReadingLimits {
        self.limits
    }

    pub fn set_count_spaces_and_punctuation(&mut self, cps: bool, wraps: bool) -> bool {
        if self.all_chars_for_cps == cps && self.all_chars_for_wraps == wraps {
            return false;
        }
        self.all_chars_for_cps = cps;
        self.all_chars_for_wraps = wraps;
        self.measures_gen += 1;
        true
    }

    pub fn set_hidden_columns(&mut self, mask: u32) -> bool {
        if self.hidden_columns == mask {
            return false;
        }
        self.hidden_columns = mask;
        true
    }

    pub fn hidden_columns(&self) -> u32 {
        self.hidden_columns
    }

    pub fn set_auto_hide_columns(&mut self, on: bool) -> bool {
        if self.auto_hide == on {
            return false;
        }
        self.auto_hide = on;
        true
    }

    pub fn auto_hide_columns(&self) -> bool {
        self.auto_hide
    }

    pub fn empty_columns(&self) -> u32 {
        let always = if self.has_source_rows() {
            HSS_COLUMN_BITS
        } else {
            0
        };
        let hidden = if self.auto_hide {
            AUTO_HIDE_BITS | always
        } else {
            always
        };
        let empty = match &self.draft {
            Some(d) => self.empty_columns & empty_columns_of(&d.line),
            None => self.empty_columns,
        };
        empty & hidden
    }

    pub fn column_shown(&self, col: GridColumn) -> bool {
        let ass = matches!(self.format, SubtitleFormat::Ass | SubtitleFormat::PlainText);
        let tmp = self.format == SubtitleFormat::TmPlayer;
        match col {
            GridColumn::Layer
            | GridColumn::Style
            | GridColumn::Actor
            | GridColumn::MarginLeft
            | GridColumn::MarginRight
            | GridColumn::MarginVertical
            | GridColumn::Effect => {
                if !ass {
                    return false;
                }
            }
            GridColumn::End | GridColumn::Cps => {
                if tmp {
                    return false;
                }
            }
            GridColumn::Speaker | GridColumn::Status if !self.has_source_rows() => return false,
            GridColumn::Translation => return self.show_original,
            _ => {}
        }
        ((self.hidden_columns | self.empty_columns()) & col.hide_bit()) == 0
    }

    pub fn set_show_original(&mut self, show: bool) {
        if self.show_original == show {
            return;
        }
        self.show_original = show;
        self.shown_text_gen += 1;
    }

    pub fn show_original(&self) -> bool {
        self.show_original
    }

    pub fn translation_mode(&self) -> bool {
        self.translation_mode
    }

    pub fn translation_counts(&self) -> (usize, usize) {
        (self.translated_lines, self.translatable_lines)
    }

    pub fn set_run_marks(&mut self, rule: Option<UnplacedRunsRule>) {
        if self.run_marks.is_some() == rule.is_some() {
            return;
        }
        self.run_marks = rule;
        self.run_marks_gen += 1;
        if let Some(document) = self.prev_doc.clone() {
            self.refresh_unplaced_runs(&document);
        }
        for row in self.rows.iter().chain(&self.draft) {
            row.unplaced_runs.set(None);
        }
    }

    fn refresh_unplaced_runs(&mut self, document: &SubtitleDocument) {
        self.unplaced_runs = self
            .run_marks
            .filter(|_| self.translation_mode)
            .and_then(|rule| rule(document));
    }

    pub fn has_unplaced_runs(&self, row: usize) -> bool {
        let (Some(unplaced_runs), Some(shown)) = (&self.unplaced_runs, self.shown_row(row)) else {
            return false;
        };
        if self.run_folded(row) {
            return false;
        }
        shown.unplaced_runs.get().unwrap_or_else(|| {
            let unplaced = unplaced_runs(&shown.line);
            shown.unplaced_runs.set(Some(unplaced));
            unplaced
        })
    }

    pub fn set_frame_timebase(&mut self, mut frames: Option<LegacyTimebase>) -> bool {
        if frames.as_ref().is_some_and(|f| !f.exact()) {
            frames = None;
        }
        if self.frames == frames {
            return false;
        }
        self.frames = frames;
        true
    }

    pub fn set_qc_marks(&mut self, marks: HashMap<LineId, Vec<String>>, current: Option<LineId>) {
        self.minimap_marks_gen += u64::from(self.qc_marks != marks);
        self.qc_marks = marks;
        self.qc_current = current;
    }

    pub fn current_misspell(&self) -> Option<CurrentMisspell> {
        self.current_misspell
    }

    pub fn set_current_misspell(&mut self, misspell: Option<CurrentMisspell>) {
        self.current_misspell = misspell;
    }

    pub fn set_row_marks(&mut self, marks: HashMap<LineId, Vec<RowMark>>) {
        self.minimap_marks_gen += u64::from(self.row_marks != marks);
        self.row_marks = marks;
    }

    pub fn set_lines_on_frame(&mut self, lines: &[LineId]) -> Vec<LineId> {
        let next: HashSet<LineId> = lines.iter().copied().collect();
        if next == self.on_frame {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for &id in &self.on_frame {
            if !next.contains(&id) {
                changed.push(id);
            }
        }
        for &id in &next {
            if !self.on_frame.contains(&id) {
                changed.push(id);
            }
        }
        self.on_frame = next;
        changed
    }

    pub fn lines_on_frame(&self) -> &HashSet<LineId> {
        &self.on_frame
    }

    pub fn set_fold_generated(&mut self, on: bool) {
        if self.fold_generated == on {
            return;
        }
        self.fold_generated = on;
        self.unfolded.clear();
        self.structure_gen += 1;
    }

    pub fn fold_generated(&self) -> bool {
        self.fold_generated
    }

    pub fn set_run_folded(&mut self, first: LineId, folded: bool) {
        let Some(row) = self.row_of(first) else {
            return;
        };
        if self.karaoke_blocks.contains_key(&row) {
            let changed = if folded {
                self.unfolded_blocks.remove(&first)
            } else {
                self.unfolded_blocks.insert(first)
            };
            self.structure_gen += u64::from(changed);
            return;
        }
        if !self.fold_generated
            || self.run_first_row(row) != Some(row)
            || self.run_folded(row) == folded
        {
            return;
        }
        if folded {
            self.unfolded.remove(&first);
        } else {
            self.unfolded.insert(first);
        }
        self.structure_gen += 1;
    }

    pub fn run_first_row(&self, row: usize) -> Option<usize> {
        let run_idx = self.rows.get(row)?.run_index?;
        Some(self.runs[run_idx].first)
    }

    pub fn run_folded(&self, first_row: usize) -> bool {
        self.fold_generated
            && self.run_first_row(first_row) == Some(first_row)
            && !self.unfolded.contains(&self.rows[first_row].line.id)
    }

    fn karaoke_block_folded(&self, block: usize) -> bool {
        self.karaoke_blocks.contains_key(&block)
            && !self.unfolded_blocks.contains(&self.rows[block].line.id)
    }

    /// The row whose fold `row` belongs to: the first of its generated run, or its karaoke block.
    pub fn fold_first_row(&self, row: usize) -> Option<usize> {
        if self.karaoke_blocks.contains_key(&row) {
            return Some(row);
        }
        self.karaoke_parts
            .get(&row)
            .copied()
            .or_else(|| self.run_first_row(row))
    }

    pub fn folded_member(&self, row: usize) -> bool {
        self.fold_first_row(row).is_some_and(|first| {
            first != row && (self.run_folded(first) || self.karaoke_block_folded(first))
        })
    }

    fn fold_rows(&self, first_row: usize) -> Range<usize> {
        let count = match self.karaoke_blocks.get(&first_row) {
            Some(parts) => 1 + parts,
            None => self.run_size(first_row),
        };
        first_row..first_row + count
    }

    pub fn run_size(&self, first_row: usize) -> usize {
        if self.run_first_row(first_row) != Some(first_row) {
            return 0;
        }
        self.rows[first_row]
            .run_index
            .map_or(0, |idx| self.runs[idx].count)
    }

    /// The Lines of the generated run or karaoke block that starts at `first_row`.
    pub fn run_lines(&self, first_row: usize) -> Vec<LineId> {
        self.fold_rows(first_row)
            .map(|r| self.rows[r].line.id)
            .collect()
    }

    /// First rows of the folded generated runs and karaoke blocks.
    pub fn folded_runs(&self) -> Vec<usize> {
        let runs = self
            .runs
            .iter()
            .map(|run| run.first)
            .filter(|&first| self.run_folded(first));
        let blocks = self
            .karaoke_blocks
            .keys()
            .copied()
            .filter(|&block| self.karaoke_block_folded(block));
        runs.chain(blocks).collect()
    }

    pub fn any_run_folded(&self) -> bool {
        self.fold_generated && self.runs.iter().any(|run| self.run_folded(run.first))
    }

    /// `selection` as a click makes it: a folded run is selected as a whole, by its first line.
    pub fn with_folded_runs(&self, mut selection: Selection) -> Selection {
        for row in self.folded_runs() {
            let lines = self.run_lines(row);
            let (first, rest) = (lines[0], &lines[1..]);
            if selection.active.is_none_or(|id| !rest.contains(&id)) {
                select_like(&mut selection, first, rest);
            }
        }
        selection
    }

    /// `selection` as folding makes it: an active line inside a run gives way to the run's first line. Covers the
    /// run starting at `first`, or every folded run.
    pub fn folded_whole(&self, mut selection: Selection, first: Option<LineId>) -> Selection {
        let rows = match first {
            Some(id) => self.row_of(id).into_iter().collect(),
            None => self.folded_runs(),
        };
        for row in rows {
            let lines = self.run_lines(row);
            let Some((&first, rest)) = lines.split_first() else {
                continue;
            };
            if selection.active.is_some_and(|id| lines.contains(&id)) {
                selection.active = Some(first);
                selection.selected.insert(first);
            }
            select_like(&mut selection, first, rest);
        }
        selection
    }

    /// Unfolds the runs that hide the active line or only part of the selection. True when there were any.
    pub fn unfold_partly_selected(&mut self) -> bool {
        let partly_selected: Vec<LineId> = self
            .folded_runs()
            .into_iter()
            .filter_map(|row| {
                let lines = self.run_lines(row);
                let active_inside = self
                    .selection
                    .active
                    .is_some_and(|id| lines[1..].contains(&id));
                let picked = lines
                    .iter()
                    .filter(|&id| self.selection.selected.contains(id))
                    .count();
                let block_alone = self.karaoke_blocks.contains_key(&row)
                    && picked == 1
                    && self.selection.selected.contains(&lines[0]);
                (active_inside || (picked > 0 && picked < lines.len() && !block_alone))
                    .then_some(lines[0])
            })
            .collect();
        for &first in &partly_selected {
            self.set_run_folded(first, false);
        }
        !partly_selected.is_empty()
    }

    fn try_incremental_update(&mut self, document: &SubtitleDocument) -> bool {
        let Some(prev) = &self.prev_doc else {
            return false;
        };
        if prev.parts().format != document.parts().format
            || prev.parts().sections.len() != document.parts().sections.len()
        {
            return false;
        }

        let mut events_section: Option<usize> = None;
        for (i, (a, b)) in prev
            .parts()
            .sections
            .iter()
            .zip(document.parts().sections.iter())
            .enumerate()
        {
            if Arc::ptr_eq(a, b) {
                continue;
            }
            if a.kind != SectionKind::Events || b.kind != SectionKind::Events {
                return false;
            }
            if events_section.is_some() {
                return false;
            }
            events_section = Some(i);
        }

        let Some(ev_idx) = events_section else {
            self.draft = None;
            self.draft_row = None;
            return true;
        };

        let old_sec = &prev.parts().sections[ev_idx];
        let new_sec = &document.parts().sections[ev_idx];
        let Some(diff_chunks) = old_sec.records.differing_chunks_pairwise(&new_sec.records) else {
            return false;
        };
        if diff_chunks.len() > 8 {
            return false;
        }

        let mut updated_rows: Vec<(usize, SharedLine)> = Vec::new();
        for (old_slice, new_slice) in diff_chunks {
            for (old_record, new_record) in old_slice.iter().zip(new_slice) {
                let Record::Line(new_line) = new_record else {
                    continue;
                };
                if !matches!(old_record, Record::Line(old_line) if old_line.id == new_line.id) {
                    return false;
                }
                let Some(&row_idx) = self.row_by_id.get(&new_line.id) else {
                    return false;
                };
                let old_row = &self.rows[row_idx];
                if Arc::ptr_eq(old_row.line.as_arc(), new_line.as_arc()) {
                    continue;
                }
                if old_row.line.visibility != new_line.visibility
                    || old_row.line.group != new_line.group
                    || old_row.line.outer_groups() != new_line.outer_groups()
                    || is_foldable_generated_line(&old_row.line)
                        != is_foldable_generated_line(new_line)
                    || (group_depth(&old_row.line) > 0
                        && (old_row.line.start.value != new_line.start.value
                            || old_row.line.end.value != new_line.end.value))
                    || (old_row.run_index.is_some()
                        && (old_row.line.start.value != new_line.start.value
                            || old_row.line.end.value != new_line.end.value
                            || old_row.line.style != new_line.style
                            || old_row.line.effect != new_line.effect))
                {
                    return false;
                }
                let old_empty = empty_columns_of(&old_row.line);
                let new_empty = empty_columns_of(new_line);
                if (!old_empty & new_empty) != 0 {
                    return false;
                }
                updated_rows.push((row_idx, new_line.clone()));
            }
        }

        let mut marks_changed =
            self.draft
                .as_ref()
                .zip(self.draft_row)
                .is_some_and(|(draft, row)| {
                    minimap_marks(&draft.line) != minimap_marks(&self.rows[row].line)
                });
        self.last_updated_rows.clear();
        if !updated_rows.is_empty() {
            for (row_idx, new_line) in updated_rows {
                marks_changed |=
                    minimap_marks(&self.rows[row_idx].line) != minimap_marks(&new_line);
                let state = line_state_of(&new_line, &self.saved_versions);
                self.empty_columns &= empty_columns_of(&new_line);
                let row = &mut self.rows[row_idx];
                if !row.line.comment {
                    self.translatable_lines -= 1;
                    if !row.line.translation().is_empty() {
                        self.translated_lines -= 1;
                    }
                }
                if !new_line.comment {
                    self.translatable_lines += 1;
                    if !new_line.translation().is_empty() {
                        self.translated_lines += 1;
                    }
                }
                row.line = new_line;
                row.state = state;
                row.invalidate_caches();
                self.last_updated_rows.push(row_idx);
            }
            self.content_gen += 1;
            self.minimap_gen += 1;
        }
        self.minimap_marks_gen += u64::from(marks_changed);
        self.draft = None;
        self.draft_row = None;
        self.prev_doc = Some(document.clone());
        true
    }

    pub fn set_document(
        &mut self,
        document: &SubtitleDocument,
        comparison: Option<&[LineComparison]>,
    ) {
        if comparison.is_none() && !self.has_comparison && self.try_incremental_update(document) {
            return;
        }

        self.rows.clear();
        self.row_by_id.clear();
        self.draft = None;
        self.draft_row = None;
        self.format = document.parts().format;
        self.script_limits = script_reading_limits(document);
        self.limits = self.script_limits.over(self.profile_limits);
        self.translation_mode = document.script_info(b"TLMode") == Some(b"Yes");
        self.refresh_unplaced_runs(document);

        let mut empty = AUTO_HIDE_BITS | HSS_COLUMN_BITS;
        let mut translated = 0usize;
        let mut translatable = 0usize;
        let mut source_use = SourceUse::default();
        for line in document.lines() {
            if let Some(source) = self.source_row_of(line.id) {
                source_use.add(source);
            }
            if !line.comment {
                translatable += 1;
                if !line.translation().is_empty() {
                    translated += 1;
                }
            }
            empty &= empty_columns_of(line);
            let idx = self.rows.len();
            let state = line_state_of(line, &self.saved_versions);
            self.row_by_id.insert(line.id, idx);
            self.rows.push(Row::new(line.clone(), state));
        }
        self.translated_lines = translated;
        self.translatable_lines = translatable;
        self.empty_columns = empty;
        self.source_use = source_use;
        self.filtered = is_filtered(document);

        let n = self.rows.len();
        let mut next_non_closed = vec![n; n + 1];
        for k in (0..n).rev() {
            let line = &self.rows[k].line;
            next_non_closed[k] =
                if line.visibility == LineVisibility::Hidden && line.is_in_closed_group() {
                    next_non_closed[k + 1]
                } else {
                    k
                };
        }
        let mark_after = |rows: &[Row], row: isize| -> HiddenBlockKind {
            let first = (row + 1).max(0) as usize;
            let next = next_non_closed[first];
            if next >= n {
                return HiddenBlockKind::None;
            }
            match rows[next].line.visibility {
                LineVisibility::VisibleBlock => {
                    let prev_is_block = row >= 0
                        && rows[row as usize].line.visibility == LineVisibility::VisibleBlock;
                    if prev_is_block {
                        HiddenBlockKind::None
                    } else {
                        HiddenBlockKind::Revealed
                    }
                }
                LineVisibility::Hidden => HiddenBlockKind::Hidden,
                LineVisibility::Visible => HiddenBlockKind::None,
            }
        };
        self.header_block = mark_after(&self.rows, -1);
        let merge_span = |slot: &mut Option<(DocumentTime, DocumentTime)>,
                          span: (DocumentTime, DocumentTime)| {
            match slot {
                Some((earliest, latest)) => {
                    if span.0 < *earliest {
                        *earliest = span.0;
                    }
                    if span.1 > *latest {
                        *latest = span.1;
                    }
                }
                None => *slot = Some(span),
            }
        };
        let mut open_groups: Vec<(usize, usize)> = Vec::new();
        for r in 0..n {
            let mark = mark_after(&self.rows, r as isize);
            let depth = group_depth(&self.rows[r].line);
            while let Some(&(top_depth, header_row)) = open_groups.last() {
                if depth <= top_depth {
                    open_groups.pop();
                    let count = self.rows[header_row].group_member_count;
                    let span = self.rows[header_row].group_time_span;
                    if let Some(&(_, parent_row)) = open_groups.last() {
                        self.rows[parent_row].group_member_count += count;
                        if let Some(span) = span {
                            merge_span(&mut self.rows[parent_row].group_time_span, span);
                        }
                    }
                } else {
                    break;
                }
            }
            let group_closed = if r + 1 < n && self.rows[r].line.group == GroupMarker::Description {
                let next = group_memberships(&self.rows[r + 1].line);
                next.get(depth) == Some(&GroupMarker::Closed)
            } else {
                false
            };
            self.rows[r].block_mark = mark;
            self.rows[r].group_closed = group_closed;
            if self.rows[r].line.group == GroupMarker::Description {
                open_groups.push((depth, r));
            } else if let Some(&(_, header_row)) = open_groups.last() {
                self.rows[header_row].group_member_count += 1;
                let span = (self.rows[r].line.start.value, self.rows[r].line.end.value);
                merge_span(&mut self.rows[header_row].group_time_span, span);
            }
        }
        while let Some((_, header_row)) = open_groups.pop() {
            let count = self.rows[header_row].group_member_count;
            let span = self.rows[header_row].group_time_span;
            if let Some(&(_, parent_row)) = open_groups.last() {
                self.rows[parent_row].group_member_count += count;
                if let Some(span) = span {
                    merge_span(&mut self.rows[parent_row].group_time_span, span);
                }
            }
        }

        self.find_karaoke_blocks();
        self.runs.clear();
        let mut unfolded = HashSet::new();
        let mut raw_runs: Vec<(usize, usize)> = Vec::new();
        for (r, row) in self.rows.iter().enumerate() {
            if !is_foldable_generated_line(&row.line) || self.source_kind(row.line.id).is_some() {
                continue;
            }
            if let Some(last) = raw_runs.last_mut()
                && last.0 + last.1 == r
            {
                last.1 += 1;
            } else {
                raw_runs.push((r, 1));
            }
        }
        for (first, count) in raw_runs {
            let run_idx = self.runs.len();
            let mut earliest = first;
            let mut latest = first;
            let mut block_row = first;
            let mut styles: Vec<String> = Vec::new();
            let mut seen_styles: HashSet<String> = HashSet::new();
            let mut effects: Vec<String> = Vec::new();
            let mut seen_effects: HashSet<String> = HashSet::new();
            let note = |list: &mut Vec<String>, seen: &mut HashSet<String>, name: String| {
                if list.len() > 8 || !seen.insert(name.clone()) {
                    return;
                }
                if list.len() == 8 {
                    list.push("…".to_owned());
                } else {
                    list.push(name);
                }
            };
            for r in first..first + count {
                self.rows[r].run_index = Some(run_idx);
                if self.rows[r].line.start.value < self.rows[earliest].line.start.value {
                    earliest = r;
                }
                if self.rows[r].line.end.value > self.rows[latest].line.end.value {
                    latest = r;
                }
                if self.rows[r].line.visibility != LineVisibility::Hidden {
                    block_row = r;
                }
                note(
                    &mut styles,
                    &mut seen_styles,
                    String::from_utf8_lossy(&self.rows[r].line.style).into_owned(),
                );
                note(
                    &mut effects,
                    &mut seen_effects,
                    String::from_utf8_lossy(&self.rows[r].line.effect).into_owned(),
                );
            }
            let first_id = self.rows[first].line.id;
            if self.unfolded.contains(&first_id) {
                unfolded.insert(first_id);
            }
            self.runs.push(GeneratedRun {
                first,
                count,
                earliest,
                latest,
                block_row,
                styles: styles.join(", "),
                effects: effects.join(", "),
            });
        }
        self.unfolded = unfolded;

        self.has_comparison = comparison.is_some();
        if let Some(comp) = comparison {
            for (r, c) in comp.iter().enumerate().take(n) {
                self.rows[r].comparison = if c.mismatch() {
                    ComparisonKind::Mismatch
                } else if c.is_match() {
                    ComparisonKind::Match
                } else {
                    ComparisonKind::None
                };
                self.rows[r].comparison_marks.clear();
                let mut m = 1usize;
                while m + 1 < c.marks.len() {
                    self.rows[r]
                        .comparison_marks
                        .push((c.marks[m], c.marks[m + 1]));
                    m += 2;
                }
            }
        }

        self.selection
            .selected
            .retain(|id| self.row_by_id.contains_key(id));
        if self
            .selection
            .active
            .is_some_and(|id| !self.row_by_id.contains_key(&id))
        {
            self.selection.active = None;
        }
        if self
            .anchor
            .is_some_and(|id| !self.row_by_id.contains_key(&id))
        {
            self.anchor = None;
        }
        self.prev_doc = Some(document.clone());
        self.last_updated_rows.clear();
        self.structure_gen += 1;
        self.content_gen += 1;
        self.minimap_gen += 1;
        self.minimap_marks_gen += 1;
    }

    fn find_karaoke_blocks(&mut self) {
        self.karaoke_blocks.clear();
        self.karaoke_parts.clear();
        let Some(source_rows) = &self.source_rows else {
            return;
        };
        let mut open: Option<(LineId, usize)> = None;
        for (row, id) in self.rows.iter().map(|row| row.line.id).enumerate() {
            match source_rows.get(&id).and_then(|source| source.kind.as_ref()) {
                Some(SourceKind::Karaoke(_)) => open = Some((id, row)),
                Some(SourceKind::KaraokePart { block, .. }) => match open {
                    Some((id, first)) if id == *block => {
                        self.karaoke_parts.insert(row, first);
                        *self.karaoke_blocks.entry(first).or_default() += 1;
                    }
                    _ => open = None,
                },
                _ => open = None,
            }
        }
    }

    /// What a `.hss` says about its Lines; `None` for every other format. Shown by the next [`Self::set_document`].
    pub fn set_source_rows(&mut self, rows: Option<SourceRows>) {
        self.source_rows = rows;
        self.prev_doc = None;
    }

    pub fn fold_all_karaoke_blocks(&mut self) {
        self.structure_gen += u64::from(!self.unfolded_blocks.is_empty());
        self.unfolded_blocks.clear();
    }

    pub fn has_source_rows(&self) -> bool {
        self.source_rows.is_some()
    }

    fn source_row_of(&self, id: LineId) -> Option<&SourceRow> {
        let is_typed = self.draft.as_ref().is_some_and(|row| row.line.id == id);
        if is_typed && let Some(source) = &self.draft_source {
            return Some(source);
        }
        self.source_rows.as_ref()?.get(&id)
    }

    fn source_kind(&self, id: LineId) -> Option<&SourceKind> {
        self.source_row_of(id)?.kind.as_ref()
    }

    pub fn source_row(&self, row: usize) -> Option<&SourceRow> {
        self.source_rows.as_ref()?;
        self.source_row_of(self.line_at(row)?)
    }

    /// The Line's details, with those of a pending edit; `None` in a format that doesn't keep any.
    pub fn details(&self, row: usize) -> Option<&LineDetails> {
        self.source_rows.as_ref()?;
        self.shown_row(row).map(|shown| &*shown.line.details)
    }

    /// Whether a shown number has a karaoke or tool glyph beside it.
    pub fn has_source_glyphs(&self) -> bool {
        self.source_use.glyphs
    }

    pub fn source_note_counts(&self) -> impl Iterator<Item = usize> {
        self.source_rows
            .iter()
            .flat_map(|rows| rows.values())
            .map(|source| source.open_notes.len())
            .filter(|&count| count > 0)
    }

    pub fn has_source_notes(&self) -> bool {
        self.source_use.notes
    }

    pub fn changed_row_runs(&self, ids: &[LineId]) -> Vec<(usize, usize)> {
        let mut rows: Vec<usize> = ids.iter().filter_map(|&id| self.row_of(id)).collect();
        rows.sort_unstable();
        rows.dedup();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for row in rows {
            if let Some(last) = runs.last_mut()
                && row == last.1 + 1
            {
                last.1 = row;
            } else {
                runs.push((row, row));
            }
        }
        runs
    }

    pub fn set_selection(
        &mut self,
        selection: Selection,
        anchor: Option<LineId>,
    ) -> SelectionChange {
        let active_moved = selection.active != self.selection.active;
        let changed_runs = if self.selection.selected.len() + selection.selected.len() > 256 {
            if self.rows.is_empty() {
                Vec::new()
            } else {
                vec![(0, self.rows.len() - 1)]
            }
        } else {
            let mut dirty_ids: Vec<LineId> = Vec::new();
            if self.selection.active != selection.active {
                if let Some(id) = self.selection.active {
                    dirty_ids.push(id);
                }
                if let Some(id) = selection.active {
                    dirty_ids.push(id);
                }
            }
            if self.anchor != anchor {
                if let Some(id) = self.anchor {
                    dirty_ids.push(id);
                }
                if let Some(id) = anchor {
                    dirty_ids.push(id);
                }
            }
            for &id in &self.selection.selected {
                if !selection.selected.contains(&id) {
                    dirty_ids.push(id);
                }
            }
            for &id in &selection.selected {
                if !self.selection.selected.contains(&id) {
                    dirty_ids.push(id);
                }
            }
            self.changed_row_runs(&dirty_ids)
        };
        self.selection = selection;
        self.anchor = anchor;
        self.selection_gen += 1;
        SelectionChange {
            active_moved,
            changed_runs,
        }
    }

    /// As [`set_draft`](Self::set_draft), for a Line of a karaoke block of a `.hss`, whose `syllables` are as it is
    /// typed.
    pub fn set_karaoke_draft(&mut self, draft: Line, syllables: Vec<StripSyllable>) -> DraftChange {
        let rows = self.source_rows.as_ref();
        let mut source = rows.and_then(|rows| rows.get(&draft.id)).cloned();
        if let Some(SourceKind::Karaoke(shown)) = source.as_mut().and_then(|row| row.kind.as_mut())
        {
            *shown = syllables;
        }
        let change = self.set_draft(Some(draft));
        self.draft_source = source;
        change
    }

    pub fn set_draft(&mut self, draft: Option<Line>) -> DraftChange {
        self.draft_source = None;
        let prev_empty = self.empty_columns();
        let prev_row = self.draft_row;
        let prev_minimap_state = self
            .draft
            .as_ref()
            .map(|d| (d.line.comment, d.line.bookmark));
        self.draft = None;
        self.draft_row = None;
        let mut changed_rows = Vec::new();
        let mut minimap_changed = false;
        if let Some(r) = prev_row
            && let Some(prev_mb) = prev_minimap_state
            && let Some(committed) = self.rows.get(r)
            && prev_mb != (committed.line.comment, committed.line.bookmark)
        {
            minimap_changed = true;
        }
        if let Some(draft_line) = draft
            && let Some(row_idx) = self.row_of(draft_line.id)
        {
            let mut shown = self.rows[row_idx].clone();
            let committed = &shown.line;
            let new_mb = (draft_line.comment, draft_line.bookmark);
            if Some(row_idx) == prev_row {
                minimap_changed = prev_minimap_state != Some(new_mb);
            } else if new_mb != (committed.comment, committed.bookmark) {
                minimap_changed = true;
            }
            if compared_text(&draft_line, self.translation_mode)
                != compared_text(committed, self.translation_mode)
                || draft_line.start.value != committed.start.value
                || draft_line.end.value != committed.end.value
                || draft_line.style != committed.style
            {
                shown.comparison = ComparisonKind::None;
                shown.comparison_marks.clear();
            }
            shown.line = SharedLine::new(draft_line);
            shown.invalidate_caches();
            self.draft = Some(shown);
            self.draft_row = Some(row_idx);
        }
        if let Some(r) = prev_row
            && Some(r) != self.draft_row
        {
            changed_rows.push(r);
        }
        if let Some(r) = self.draft_row {
            changed_rows.push(r);
        }
        changed_rows.sort_unstable();
        if !changed_rows.is_empty() {
            self.content_gen += 1;
            self.draft_gen += 1;
            self.last_updated_rows = changed_rows.clone();
            if minimap_changed {
                self.minimap_gen += 1;
                self.minimap_marks_gen += 1;
            }
        }
        DraftChange {
            changed_rows,
            empty_columns_changed: self.empty_columns() != prev_empty,
        }
    }

    pub fn set_review_marks(&mut self, marks: &HashMap<LineId, ReviewMark>) {
        for row in self.rows.iter_mut().chain(&mut self.draft) {
            row.review = marks.get(&row.line.id).cloned();
            *row.added_words.borrow_mut() = None;
        }
    }

    pub fn review_state(&self, row: usize) -> ReviewState {
        if self.run_folded(row) {
            return ReviewState::None;
        }
        match self.review_mark(row) {
            None => ReviewState::None,
            Some(mark) if mark.edited_since => ReviewState::EditedSince,
            Some(_) => ReviewState::Waiting,
        }
    }

    /// UTF-16 ranges of the row's shown text that its changes waiting for review added.
    pub fn review_added_words(&self, row: usize, added: AddedWordsFn) -> Vec<Range<usize>> {
        let (false, Some(shown)) = (self.run_folded(row), self.shown_row(row)) else {
            return Vec::new();
        };
        let Some(review) = &shown.review else {
            return Vec::new();
        };
        if let Some(cached) = shown.added_words.borrow().as_ref()
            && cached.generation == self.shown_text_gen
        {
            return cached.words.clone();
        }
        let before = review.before.as_ref().map_or_else(String::new, |line| {
            self.shown_text_of(&Row::new(SharedLine::new(line.clone()), 0))
        });
        let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
        let words = added(&units(&before), &units(&self.shown_text_of(shown)));
        *shown.added_words.borrow_mut() = Some(CachedAddedWords {
            generation: self.shown_text_gen,
            words: words.clone(),
        });
        words
    }

    pub fn review_mark(&self, row: usize) -> Option<&ReviewMark> {
        self.shown_row(row).and_then(|r| r.review.as_ref())
    }

    pub fn row_of(&self, id: LineId) -> Option<usize> {
        self.row_by_id.get(&id).copied()
    }

    pub fn line_at(&self, row: usize) -> Option<LineId> {
        self.rows.get(row).map(|r| r.line.id)
    }

    pub fn record_at(&self, row: usize) -> Option<&Line> {
        self.rows.get(row).map(|r| &*r.line)
    }

    fn shown_row(&self, row: usize) -> Option<&Row> {
        if self.draft_row == Some(row)
            && let Some(draft) = &self.draft
        {
            return Some(draft);
        }
        self.rows.get(row)
    }

    pub fn is_draft_row(&self, row: usize) -> bool {
        self.draft_row == Some(row)
    }

    pub fn is_filtered(&self) -> bool {
        self.filtered
    }

    pub fn header_block(&self) -> HiddenBlockKind {
        self.header_block
    }

    pub fn row_kind(&self, row: usize) -> RowKind {
        let Some(r) = self.shown_row(row) else {
            return RowKind::Dialogue;
        };
        if self.run_folded(row) {
            return RowKind::FoldedRun;
        }
        match self.source_kind(r.line.id) {
            Some(SourceKind::Included { .. }) => return RowKind::IncludedLine,
            Some(SourceKind::Karaoke(_) | SourceKind::KaraokePart { .. }) => {
                return RowKind::KaraokeBlock;
            }
            None => {}
        }
        if r.line.group == GroupMarker::Description {
            return RowKind::GroupHeader;
        }
        if r.run_index.is_some() {
            return RowKind::GeneratedLine;
        }
        if r.line.comment {
            return RowKind::Comment;
        }
        RowKind::Dialogue
    }

    pub fn fold_state(&self, row: usize) -> FoldState {
        let Some(r) = self.shown_row(row) else {
            return FoldState::NotRunFirst;
        };
        if self.karaoke_blocks.contains_key(&row) {
            return if self.karaoke_block_folded(row) {
                FoldState::Folded
            } else {
                FoldState::Unfolded
            };
        }
        if !self.fold_generated {
            return FoldState::NotRunFirst;
        }
        let Some(idx) = r.run_index else {
            return FoldState::NotRunFirst;
        };
        if self.runs[idx].first != row {
            return FoldState::NotRunFirst;
        }
        if self.run_folded(row) {
            FoldState::Folded
        } else {
            FoldState::Unfolded
        }
    }

    pub fn block_mark(&self, row: usize) -> HiddenBlockKind {
        let Some(r) = self.shown_row(row) else {
            return HiddenBlockKind::None;
        };
        if let Some(idx) = r.run_index
            && self.runs[idx].first == row
            && self.run_folded(row)
        {
            return self.rows[self.runs[idx].block_row].block_mark;
        }
        r.block_mark
    }

    pub fn hidden_block_row(&self, row: usize) -> usize {
        if let Some(r) = self.shown_row(row)
            && let Some(idx) = r.run_index
            && self.runs[idx].first == row
            && self.run_folded(row)
        {
            return self.runs[idx].block_row;
        }
        row
    }

    pub fn group_closed(&self, row: usize) -> bool {
        self.shown_row(row).is_some_and(|r| r.group_closed)
    }

    pub fn group_member_count(&self, row: usize) -> usize {
        self.shown_row(row).map_or(0, |r| r.group_member_count)
    }

    pub fn group_time_span(&self, row: usize) -> Option<(DocumentTime, DocumentTime)> {
        self.shown_row(row).and_then(|r| r.group_time_span)
    }

    pub fn group_depth_at(&self, row: usize) -> usize {
        self.shown_row(row).map_or(0, |r| group_depth(&r.line))
    }

    pub fn comparison_kind(&self, row: usize) -> ComparisonKind {
        if self.run_folded(row) {
            return ComparisonKind::None;
        }
        self.shown_row(row)
            .map_or(ComparisonKind::None, |r| r.comparison)
    }

    pub fn comparison_marks(&self, row: usize) -> Vec<(i32, i32)> {
        if self.run_folded(row) {
            return Vec::new();
        }
        self.shown_row(row)
            .map(|r| r.comparison_marks.clone())
            .unwrap_or_default()
    }

    pub fn line_state_at(&self, row: usize) -> u32 {
        if self.run_folded(row) {
            return 0;
        }
        self.shown_row(row).map_or(0, |r| r.state)
    }

    pub fn is_on_frame(&self, row: usize) -> bool {
        self.shown_row(row)
            .is_some_and(|r| self.on_frame.contains(&r.line.id))
    }

    pub fn is_selected(&self, row: usize) -> bool {
        self.shown_row(row)
            .is_some_and(|r| self.selection.selected.contains(&r.line.id))
    }

    pub fn is_active(&self, row: usize) -> bool {
        self.shown_row(row)
            .is_some_and(|r| self.selection.active == Some(r.line.id))
    }

    pub fn is_anchor(&self, row: usize) -> bool {
        self.shown_row(row)
            .is_some_and(|r| self.anchor == Some(r.line.id))
    }

    pub fn is_untranslated(&self, row: usize) -> bool {
        if self.run_folded(row) {
            return false;
        }
        self.shown_row(row).is_some_and(|r| {
            self.translation_mode
                && !self.show_original
                && !r.line.comment
                && r.line.translation().is_empty()
        })
    }

    fn ensure_measures(&self, r: &Row) {
        let needs = r
            .measures
            .borrow()
            .as_ref()
            .is_none_or(|c| c.generation != self.measures_gen);
        if !needs {
            return;
        }
        let mut cached = CachedMeasures {
            generation: self.measures_gen,
            ..CachedMeasures::default()
        };
        if !r.line.comment && r.line.group != GroupMarker::Description {
            let text_cow;
            let syllable_text;
            let text: &str = if self.translation_mode && !r.line.translation().is_empty() {
                text_cow = String::from_utf8_lossy(r.line.translation());
                &text_cow
            } else if matches!(self.source_kind(r.line.id), Some(SourceKind::Karaoke(_))) {
                text_cow = String::from_utf8_lossy(&r.line.text);
                syllable_text = SyllableText::of(TimedKaraoke {
                    text: &text_cow,
                    start: r.line.start.value,
                    end: r.line.end.value,
                });
                syllable_text.drawn()
            } else {
                text_cow = String::from_utf8_lossy(&r.line.text);
                &text_cow
            };
            let measured = measure_line(
                text,
                self.format,
                MeasureOptions {
                    all_chars_for_cps: self.all_chars_for_cps,
                    all_chars_for_wraps: self.all_chars_for_wraps,
                    line_length: self.limits.line_length,
                    max_lines: self.limits.max_lines,
                },
            );
            if self.format != SubtitleFormat::TmPlayer {
                let cps = legacy_cps(
                    measured.chars,
                    r.line.start.value.microseconds() / 1_000,
                    r.line.end.value.microseconds() / 1_000,
                );
                cached.cps = cps.to_string();
                cached.cps_severity = cps_severity(self.limits, cps);
            }
            cached.wraps = measured.wraps;
            cached.bad_wraps = measured.bad_wraps;
        }
        *r.measures.borrow_mut() = Some(cached);
    }

    pub fn cps_severity_at(&self, row: usize) -> f64 {
        if self.run_folded(row) {
            return 0.0;
        }
        let Some(r) = self.shown_row(row) else {
            return 0.0;
        };
        self.ensure_measures(r);
        r.measures.borrow().as_ref().map_or(0.0, |m| m.cps_severity)
    }

    pub fn bad_wraps_at(&self, row: usize) -> bool {
        if self.run_folded(row) {
            return false;
        }
        let Some(r) = self.shown_row(row) else {
            return false;
        };
        self.ensure_measures(r);
        r.measures.borrow().as_ref().is_some_and(|m| m.bad_wraps)
    }

    fn shown_text_of(&self, r: &Row) -> String {
        if let Some(cached) = r.shown_text.borrow().as_ref()
            && cached.generation == self.shown_text_gen
        {
            return cached.text.clone();
        }
        if let Some(SourceKind::Karaoke(syllables)) = self.source_kind(r.line.id) {
            return strip_text(syllables);
        }
        let src =
            if !self.show_original && self.translation_mode && !r.line.translation().is_empty() {
                r.line.translation()
            } else {
                &r.line.text
            };
        let mut text = String::from_utf8_lossy(src).into_owned();
        let is_kanji = matches!(
            self.source_kind(r.line.id),
            Some(SourceKind::KaraokePart {
                translation: false,
                ..
            })
        );
        if is_kanji {
            text = swap_tags_str(&text, self.format, "");
        } else if self.tags_swapped() {
            text = swap_tags_str(&text, self.format, self.effective_tag_swap());
        }
        *r.shown_text.borrow_mut() = Some(CachedShownText {
            generation: self.shown_text_gen,
            text: text.clone(),
        });
        text
    }

    pub fn spell_marks_at(&self, row: usize) -> Vec<(usize, usize)> {
        if self.run_folded(row) {
            return Vec::new();
        }
        let Some(r) = self.shown_row(row) else {
            return Vec::new();
        };
        if matches!(
            self.source_kind(r.line.id),
            Some(SourceKind::Karaoke(_) | SourceKind::Included { .. })
        ) {
            return Vec::new();
        }
        if let Some(cached) = r.spell_marks.borrow().as_ref()
            && cached.generation == self.spell_gen
        {
            return cached.marks.clone();
        }
        let marks = if let Some(ref spell) = self.spelling
            && !r.line.comment
            && !r.line.text.is_empty()
            && !self.translation_mode
        {
            let text = String::from_utf8_lossy(&r.line.text);
            let swap_len = self
                .tags_swapped()
                .then(|| self.effective_tag_swap().encode_utf16().count());
            spell(&text, self.format, swap_len)
        } else {
            Vec::new()
        };
        *r.spell_marks.borrow_mut() = Some(CachedSpellMarks {
            generation: self.spell_gen,
            marks: marks.clone(),
        });
        marks
    }

    pub fn current_spell_mark_at(&self, row: usize) -> Option<(usize, usize)> {
        if self.run_folded(row) {
            return None;
        }
        let misspell = self.current_misspell?;
        let r = self.shown_row(row)?;
        if r.line.id != misspell.line {
            return None;
        }
        let raw = String::from_utf8_lossy(&r.line.text);
        let raw_u16: Vec<u16> = raw.encode_utf16().collect();
        let shown_offset = |raw_off: usize| -> usize {
            if !self.tags_swapped() {
                return raw_off;
            }
            let prefix = String::from_utf16_lossy(&raw_u16[..raw_off.min(raw_u16.len())]);
            swap_tags_str(&prefix, self.format, self.effective_tag_swap())
                .encode_utf16()
                .count()
        };
        let start = shown_offset(misspell.start);
        let end = shown_offset(misspell.end + 1).saturating_sub(1);
        self.spell_marks_at(row)
            .into_iter()
            .find(|&(s, e)| s <= end && e >= start)
    }

    pub fn qc_note_counts(&self) -> impl Iterator<Item = usize> {
        self.qc_marks.values().map(Vec::len)
    }

    pub fn has_qc_notes(&self) -> bool {
        self.qc_marks
            .iter()
            .any(|(&id, notes)| !notes.is_empty() && self.row_of(id).is_some())
    }

    pub fn has_row_marks(&self) -> bool {
        self.row_marks
            .iter()
            .any(|(&id, marks)| !marks.is_empty() && self.row_of(id).is_some())
    }

    pub fn qc_notes_at(&self, row: usize) -> &[String] {
        self.shown_row(row)
            .and_then(|r| self.qc_marks.get(&r.line.id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn qc_current_at(&self, row: usize) -> bool {
        self.qc_current.is_some() && self.line_at(row) == self.qc_current
    }

    pub fn row_marks_at(&self, row: usize) -> &[RowMark] {
        self.shown_row(row)
            .and_then(|r| self.row_marks.get(&r.line.id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn start_text(&self, line: &Line) -> String {
        self.start_time_text(line.start.value, line.start_frame())
    }

    fn end_text(&self, line: &Line) -> String {
        self.end_time_text(line.end.value, line.end_frame())
    }

    pub fn start_time_text(&self, start: DocumentTime, frame: Option<i64>) -> String {
        let ms = start.microseconds() / 1_000;
        match &self.frames {
            Some(frames) => frames.frame_at(ms as i32).to_string(),
            None => format_legacy_time(ms, frame, self.format),
        }
    }

    pub fn end_time_text(&self, end: DocumentTime, frame: Option<i64>) -> String {
        let ms = end.microseconds() / 1_000;
        match &self.frames {
            Some(frames) => (frames.frame_at(ms as i32) - 1).to_string(),
            None => format_legacy_time(ms, frame, self.format),
        }
    }

    /// A made Line's cell. It has no number, and its speed and wraps say nothing about the source.
    /// Its text folds tags in every tags mode, and `drawing` stands for one that is only a drawing.
    pub fn made_line_text(
        &self,
        line: &GeneratedAssLine,
        column: GridColumn,
        drawing: &str,
    ) -> String {
        match column {
            GridColumn::Number => "\u{21b3}".to_owned(),
            GridColumn::Layer => line.layer.to_string(),
            GridColumn::Start => self.start_time_text(line.start, None),
            GridColumn::End => self.end_time_text(line.end, None),
            GridColumn::Style => line.style.clone(),
            GridColumn::Actor | GridColumn::Speaker => line.actor.clone(),
            GridColumn::MarginLeft => line.margin_left.to_string(),
            GridColumn::MarginRight => line.margin_right.to_string(),
            GridColumn::MarginVertical => line.margin_vertical.to_string(),
            GridColumn::Effect => line.effect.clone(),
            GridColumn::Text => match made_text(&line.text, &self.tag_swap.replace('&', "")) {
                MadeText::Words(words) => words,
                MadeText::Drawing => drawing.to_owned(),
            },
            GridColumn::Status | GridColumn::Cps | GridColumn::Wraps | GridColumn::Translation => {
                String::new()
            }
        }
    }

    pub fn display_text(&self, row: usize, column: GridColumn) -> String {
        let Some(r) = self.shown_row(row) else {
            return String::new();
        };
        if let Some(idx) = r.run_index
            && self.runs[idx].first == row
            && self.run_folded(row)
        {
            let run = &self.runs[idx];
            return match column {
                GridColumn::Number => format!("{}–{}", run.first + 1, run.first + run.count),
                GridColumn::Start => self.start_text(&self.rows[run.earliest].line),
                GridColumn::End => self.end_text(&self.rows[run.latest].line),
                GridColumn::Style => run.styles.clone(),
                GridColumn::Effect => run.effects.clone(),
                GridColumn::Text => format!("{} generated lines", run.count),
                _ => String::new(),
            };
        }
        if r.line.group == GroupMarker::Description {
            return match column {
                GridColumn::Text => self.shown_text_of(r),
                _ => String::new(),
            };
        }
        match column {
            GridColumn::Number => (row + 1).to_string(),
            GridColumn::Layer => r.line.layer.value.to_string(),
            GridColumn::Start => self.start_text(&r.line),
            GridColumn::End => self.end_text(&r.line),
            GridColumn::Style => String::from_utf8_lossy(&r.line.style).into_owned(),
            GridColumn::Actor => String::from_utf8_lossy(&r.line.actor).into_owned(),
            GridColumn::Speaker => r.line.speaker().into_owned(),
            GridColumn::Status => String::new(),
            GridColumn::MarginLeft => r.line.margin_left.value.to_string(),
            GridColumn::MarginRight => r.line.margin_right.value.to_string(),
            GridColumn::MarginVertical => r.line.margin_vertical.value.to_string(),
            GridColumn::Effect => String::from_utf8_lossy(&r.line.effect).into_owned(),
            GridColumn::Cps => {
                self.ensure_measures(r);
                r.measures
                    .borrow()
                    .as_ref()
                    .map(|m| m.cps.clone())
                    .unwrap_or_default()
            }
            GridColumn::Wraps => {
                self.ensure_measures(r);
                r.measures
                    .borrow()
                    .as_ref()
                    .map(|m| m.wraps.clone())
                    .unwrap_or_default()
            }
            GridColumn::Text => self.shown_text_of(r),
            GridColumn::Translation => String::from_utf8_lossy(r.line.translation()).into_owned(),
        }
    }

    pub fn matches_text(&self, row: usize, needle: &str) -> bool {
        let Some(line) = self.record_at(row) else {
            return false;
        };
        let lower_needle = needle.to_lowercase();
        let has = |bytes: &[u8]| {
            String::from_utf8_lossy(bytes)
                .to_lowercase()
                .contains(&lower_needle)
        };
        let has_without_tags = |bytes: &[u8]| {
            let s = String::from_utf8_lossy(bytes);
            swap_tags_str(&s, self.format, "")
                .to_lowercase()
                .contains(&lower_needle)
        };
        has_without_tags(&line.text)
            || (self.translation_mode && has_without_tags(line.translation()))
            || has(&line.actor)
            || (self.has_source_rows()
                && (line.details.speaker.as_deref()).is_some_and(|speaker| has(speaker.as_bytes())))
            || has(&line.effect)
            || has(&line.style)
    }
}

pub type FilterPredicate = Box<dyn Fn(&Line) -> bool + Send + Sync>;

/// Filtered row projection over [`LineTableModel`], avoiding refilters on marks/selection-only updates.
pub struct LineFilterModel {
    predicate: Option<FilterPredicate>,
    text: String,
    pinned: Option<LineId>,
    visible_rows: Vec<usize>,
    source_to_proxy: HashMap<usize, usize>,
    every_line_passes: bool,
    made: MadeRows,
    last_structure_gen: u64,
    last_content_gen: u64,
    refilter_count: u64,
}

impl Default for LineFilterModel {
    fn default() -> Self {
        Self::new()
    }
}

impl LineFilterModel {
    pub fn new() -> Self {
        Self {
            predicate: None,
            text: String::new(),
            pinned: None,
            visible_rows: Vec::new(),
            source_to_proxy: HashMap::new(),
            every_line_passes: true,
            made: MadeRows::default(),
            last_structure_gen: 0,
            last_content_gen: 0,
            refilter_count: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.predicate.is_some() || !self.text.is_empty()
    }

    pub fn refilter_count(&self) -> u64 {
        self.refilter_count
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_predicate(&mut self, model: &LineTableModel, predicate: Option<FilterPredicate>) {
        self.predicate = predicate;
        self.rebuild(model);
    }

    pub fn set_text(&mut self, model: &LineTableModel, text: impl Into<String>) {
        let next = text.into();
        if self.text == next {
            return;
        }
        self.text = next;
        self.pin_active(model);
        self.rebuild(model);
    }

    pub fn on_active_changed(&mut self, model: &LineTableModel) {
        let prev = self.pinned;
        self.pin_active(model);
        if !self.text.is_empty() && self.pinned != prev {
            self.rebuild(model);
        }
    }

    pub fn sync(&mut self, model: &LineTableModel) {
        if self.last_structure_gen != model.structure_generation() {
            self.rebuild(model);
            return;
        }
        let next_content = model.content_generation();
        if self.last_content_gen == next_content {
            return;
        }
        if !self.is_active() {
            self.last_content_gen = next_content;
            return;
        }
        if next_content != self.last_content_gen + 1 {
            self.rebuild(model);
            return;
        }
        let flipped = model.last_updated_rows().iter().any(|&row| {
            let check = if model.folded_member(row) {
                model.fold_first_row(row).unwrap_or(row)
            } else {
                row
            };
            self.source_to_proxy.contains_key(&check) != self.accepts_row(model, check)
        });
        if flipped {
            self.rebuild(model);
        } else {
            self.every_line_passes &= model
                .last_updated_rows()
                .iter()
                .all(|&row| self.passes(model, row));
            self.last_content_gen = next_content;
        }
    }

    fn pin_active(&mut self, model: &LineTableModel) {
        let active = model.selection().active;
        let row = active.and_then(|id| model.row_of(id));
        self.pinned = if let Some(r) = row
            && !self.text.is_empty()
            && model.matches_text(r, &self.text)
        {
            active
        } else {
            None
        };
    }

    pub fn passes(&self, model: &LineTableModel, source_row: usize) -> bool {
        if !self.is_active() {
            return true;
        }
        let Some(record) = model.record_at(source_row) else {
            return false;
        };
        let pred_ok = self.predicate.as_ref().is_none_or(|p| p(record));
        let text_ok = self.text.is_empty()
            || Some(record.id) == self.pinned
            || model.matches_text(source_row, &self.text);
        pred_ok && text_ok
    }

    /// The lines that pass, folded run members included; `None` is every line.
    pub fn passing_lines(&self, model: &LineTableModel) -> Option<HashSet<LineId>> {
        (!self.every_line_passes).then(|| {
            (0..model.row_count())
                .filter(|&row| self.passes(model, row))
                .filter_map(|row| model.line_at(row))
                .collect()
        })
    }

    fn accepts_row(&self, model: &LineTableModel, source_row: usize) -> bool {
        if model.folded_member(source_row) {
            return false;
        }
        if model.fold_state(source_row) == FoldState::Folded {
            return model.fold_rows(source_row).any(|r| self.passes(model, r));
        }
        self.passes(model, source_row)
    }

    pub fn rebuild(&mut self, model: &LineTableModel) {
        self.visible_rows.clear();
        self.source_to_proxy.clear();
        for source_row in 0..model.row_count() {
            if self.accepts_row(model, source_row) {
                let proxy = self.visible_rows.len();
                self.visible_rows.push(source_row);
                self.source_to_proxy.insert(source_row, proxy);
            }
        }
        self.every_line_passes = self.visible_rows.len() == model.row_count()
            || (0..model.row_count()).all(|row| self.passes(model, row));
        self.last_structure_gen = model.structure_generation();
        self.last_content_gen = model.content_generation();
        self.place_made(model);
    }

    fn place_made(&mut self, model: &LineTableModel) {
        self.made.place(model, &self.visible_rows);
        self.refilter_count += 1;
    }

    /// Shows `runs` below their sources, each folded unless it was opened before.
    pub fn set_made_runs(&mut self, model: &LineTableModel, runs: Vec<MadeRun>) {
        self.made.set(runs);
        self.place_made(model);
    }

    pub fn close_made_runs(&mut self, model: &LineTableModel) {
        self.made.close_all();
        self.place_made(model);
    }

    pub fn set_made_run_open(&mut self, model: &LineTableModel, source: LineId, open: bool) {
        if self.made.set_open(source, open) {
            self.place_made(model);
        }
    }

    /// `NotRunFirst` for a source without made Lines.
    pub fn made_fold_state(&self, source: LineId) -> FoldState {
        self.made.fold_state(source)
    }

    pub fn row_count(&self) -> usize {
        self.visible_rows.len() + self.made.height()
    }

    pub fn shown_row(&self, proxy_row: usize) -> Option<ShownRow> {
        match self.made.at(proxy_row) {
            Ok(made) => Some(ShownRow::Made(made)),
            Err(line) => self.visible_rows.get(line).copied().map(ShownRow::Line),
        }
    }

    /// The Document's row shown at `proxy_row`; `None` for a made row too.
    pub fn source_row(&self, proxy_row: usize) -> Option<usize> {
        match self.shown_row(proxy_row)? {
            ShownRow::Line(row) => Some(row),
            ShownRow::Made(_) => None,
        }
    }

    pub fn proxy_row(&self, source_row: usize) -> Option<usize> {
        let line = self.shown_line_of(source_row)?;
        Some(self.made.row_of_line(line))
    }

    pub fn proxy_row_of_made(&self, row: MadeRow) -> Option<usize> {
        self.made.row_of(row)
    }

    pub(crate) fn shown_line_count(&self) -> usize {
        self.visible_rows.len()
    }

    pub(crate) fn shown_line(&self, line: usize) -> Option<usize> {
        self.visible_rows.get(line).copied()
    }

    pub(crate) fn shown_line_of(&self, source_row: usize) -> Option<usize> {
        self.source_to_proxy.get(&source_row).copied()
    }

    pub(crate) fn first_shown_line_from(&self, source_row: usize) -> Option<usize> {
        let shown = self.visible_rows.partition_point(|&row| row < source_row);
        (shown < self.visible_rows.len()).then_some(shown)
    }

    pub fn hidden_selected_count(&self, model: &LineTableModel) -> usize {
        model
            .selection()
            .selected
            .iter()
            .filter(|&&id| model.row_of(id).is_some_and(|r| !self.passes(model, r)))
            .count()
    }

    pub fn nearest_visible_row(&self, model: &LineTableModel, id: LineId) -> Option<usize> {
        let source = model.row_of(id)? as isize;
        let rows = model.row_count() as isize;
        for distance in 0..rows {
            for candidate in [source + distance, source - distance] {
                if candidate < 0 || candidate >= rows {
                    continue;
                }
                if let Some(proxy) = self.proxy_row(candidate as usize) {
                    return Some(proxy);
                }
            }
        }
        None
    }
}
