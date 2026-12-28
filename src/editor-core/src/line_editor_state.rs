use std::collections::BTreeSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use hikari_document::{
    Command, CommandRefusal, ContentId, DocumentSession, DraftChange, DraftProblem,
    InvalidCommitPolicy, Selection, SessionSerial, SubtitleDocument,
};
use hikari_grid_core::speakers;
use hikari_grid_core::split::{SplitTimes, split_at_cursor, split_text_at};
use hikari_grid_core::timebase::LegacyTimebase as GridTimebase;
use hikari_hss::{SyllableText, TimedKaraoke};
use hikari_settings::{Settings, SettingsStorage, ids};
use hikari_subtitle::{
    DetailsChange, DocumentTime, Line, LineDetails, LineId, LineVisibility, LockReason, SharedLine,
    SubtitleFormat, TimeField,
};

use crate::colour::TagColour;
use crate::editor_fields::{
    EditorTimeTexts, LAYER_RANGE, LegacyTimebase, MARGIN_RANGE, TimeCtrlForm, TimeFieldForm,
    TimeFieldRole, edited_duration_text, editor_time_texts, field_precision_time, layer_value,
    legacy_alignment, micro_dvd_field_time, time_ctrl_form, time_field_form, typed_time,
};
use crate::editor_font_colour::{
    FontValues, StepResult, apply_steps, apply_steps_to_line, caret_after_dialog, change_colour,
    change_colour_in_line, colour_in_effect, colour_non_ass_step, default_font_values,
    font_in_effect, font_steps,
};
use crate::measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
use crate::snippet::SnippetWalk;
use crate::style_values::{StyleValues, decode_styles, style_tag_value};
use crate::syntax::{SyntaxRun, TextState, colour_runs_into, text_state};
use crate::tag_buttons::TagButtonType;
use crate::tag_commands::{
    EditorText, NonAssFormat, apply_tag_button, insert_tag_button_text, toggle_non_ass_tag,
    toggle_tag,
};
use crate::tag_list_controller::TagListController;
use crate::tag_transfer::{
    MAX_TAG_TRANSFER_STYLES, MAX_TAG_TRANSFER_UNITS, OriginalTags, RUN_ORDER_KEY, RunPlacement,
    TagRun, TranslationDraft, compose_translation, draft_of_original, keep_held_placements,
    match_runs, next_unplaced_run, place_run, placement_holds, read_original_tags,
    read_translation, read_translation_in_order, run_order, run_order_value, saved_run_order,
    shift_placements, suggest_placements,
};
use crate::text_projection::{
    MapRefusal, display_offset, grapheme_boundaries_utf16, mapped_replace, project, raw_offset,
    to_utf8, to_utf16,
};
use crate::typing_steps::TypingSteps;
use crate::word_diff::{DiffKind, DiffPart, word_diff};

/// Gap between typing edits that splits consecutive commits into separate undo steps.
pub const TYPING_BURST_GAP_MS: u64 = 1000;

/// CPS and line-length thresholds applied by the editor measures readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingLimits {
    pub cps_warning: i32,
    pub cps_error: i32,
    pub line_length: i32,
    pub max_lines: i32,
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

fn parse_positive_i32(raw: Option<&[u8]>) -> Option<i32> {
    let text = std::str::from_utf8(raw?).ok()?;
    let parsed = text.parse::<i32>().ok()?;
    (parsed > 0).then_some(parsed)
}

fn profile_reading_limits<S: SettingsStorage>(settings: &Settings<S>) -> ReadingLimits {
    let clamp = |id: &str| settings.integer(id).clamp(1, 1000) as i32;
    ReadingLimits {
        cps_warning: clamp(ids::GRID_CPS_WARNING),
        cps_error: clamp(ids::GRID_CPS_ERROR),
        line_length: clamp(ids::GRID_LINE_LENGTH),
        max_lines: clamp(ids::GRID_MAX_LINES),
    }
}

fn reading_limits(document: &SubtitleDocument, profile: ReadingLimits) -> ReadingLimits {
    ReadingLimits {
        cps_warning: parse_positive_i32(document.script_info(b"Hikari CPS Warning"))
            .unwrap_or(profile.cps_warning),
        cps_error: parse_positive_i32(document.script_info(b"Hikari CPS Error"))
            .unwrap_or(profile.cps_error),
        line_length: parse_positive_i32(document.script_info(b"Hikari Line Length"))
            .unwrap_or(profile.line_length),
        max_lines: parse_positive_i32(document.script_info(b"Hikari Max Lines"))
            .unwrap_or(profile.max_lines),
    }
}

fn cps_severity(limits: &ReadingLimits, cps: i32) -> f64 {
    let from = limits.cps_warning;
    let to = from.max(limits.cps_error);
    if cps <= from {
        return 0.0;
    }
    (f64::from(cps - from + 1) / f64::from(to - from + 1)).min(1.0)
}

/// User preferences controlling editor metrics, live commits, and line breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorOptions {
    pub live_editing: bool,
    pub dont_advance_on_times: bool,
    pub all_chars_for_cps: bool,
    pub all_chars_for_wraps: bool,
    pub limits: ReadingLimits,
    pub soft_line_break: bool,
    pub save_after_character_count: u32,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            live_editing: true,
            dont_advance_on_times: false,
            all_chars_for_cps: false,
            all_chars_for_wraps: false,
            limits: ReadingLimits::default(),
            soft_line_break: false,
            save_after_character_count: 1,
        }
    }
}

impl EditorOptions {
    /// Reads editor options from profile [`Settings`].
    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self {
            live_editing: !settings.boolean(ids::VIDEO_DISABLE_LIVE_EDITING),
            dont_advance_on_times: settings.boolean(ids::EDITOR_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT),
            all_chars_for_cps: settings.boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS),
            all_chars_for_wraps: settings.boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS),
            limits: profile_reading_limits(settings),
            soft_line_break: settings.boolean(ids::EDITOR_SOFT_LINE_BREAK),
            save_after_character_count: settings
                .integer(ids::EDITOR_SAVE_AFTER_CHARACTER_COUNT)
                .clamp(0, 10_000) as u32,
        }
    }
}

/// Which text field in the line editor is targeted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorTextRole {
    #[default]
    Original = 0,
    Translation = 1,
}

impl EditorTextRole {
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Which margin input in the line editor is targeted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarginSlot {
    Left = 0,
    Right = 1,
    Vertical = 2,
}

/// Typed problem reported by editor operations (formatted to prose in the UI layer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorProblem {
    #[default]
    None,
    ReadOnly,
    Protected,
    LineLocked(LockReason),
    InvalidDraft(DraftProblem),
    InvalidTime(TimeFieldRole),
    MarginNotWhole,
    ProtectedSpanEdit(MapRefusal),
    CommandRefused(CommandRefusal),
    UnconfirmedTranslationOnly,
    SearchTranslationOnly,
    NoUnconfirmedLines,
    NoUntranslatedLines,
    NothingToRevert,
    NothingToSplit,
}

/// Whether `line` shows the kanji or the translation of the karaoke block of a Line before it.
fn is_karaoke_part(session: &DocumentSession, line: LineId) -> bool {
    session.line_lock(line) == Some(LockReason::KaraokePart)
}

fn timed_karaoke<'a>(line: &Line, text: &'a str) -> TimedKaraoke<'a> {
    TimedKaraoke {
        text,
        start: line.start.value,
        end: line.end.value,
    }
}

fn unfinished_edit_problem(session: &DocumentSession) -> EditorProblem {
    session
        .draft_problem()
        .map_or(EditorProblem::None, EditorProblem::InvalidDraft)
}

/// An unfinished edit that breaks a rule is why a command is refused, so it names the problem.
fn refused(session: &DocumentSession, refusal: CommandRefusal) -> EditorProblem {
    session.draft_problem().map_or(
        EditorProblem::CommandRefused(refusal),
        EditorProblem::InvalidDraft,
    )
}

/// Time distribution strategy when splitting a subtitle line at the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitTimeMode {
    Estimate,
    Keep,
    AtVideoMs(i64),
}

/// UI-ready description of one transferable tag run in the active original line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagRunInfo {
    pub number: i32,
    pub text: String,
    pub kinds: Vec<RunKind>,
    pub colour: Option<[u8; 3]>,
    pub italic: bool,
    pub bold: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub placed: bool,
    pub original_start: usize,
    pub original_end: usize,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub suggested_start: Option<usize>,
    pub suggested_end: Option<usize>,
}

fn untyped_time(value: DocumentTime) -> TimeField {
    TimeField::empty(value)
}

#[derive(Clone)]
struct CarriedTranslation {
    translation: Vec<u8>,
    order: Vec<i32>,
    extra: Vec<hikari_subtitle::Extradata>,
}

struct CarryInfo {
    tags: OriginalTags,
    leading: Vec<u8>,
    trailing: Vec<u8>,
}

fn run_turns_on(tags: &OriginalTags, run: &TagRun, prop: &str) -> bool {
    let k = to_utf16(prop);
    let val = run.differs.get(&k).or_else(|| tags.base.get(&k));
    val.is_some_and(|v| to_utf8(v).trim().parse::<i64>().is_ok_and(|n| n != 0))
}

/// What a formatted part of the original changes, in the order it is listed to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunKind {
    Italic,
    Bold,
    Underline,
    Strikeout,
    Colour,
    Transparency,
    Font,
    Size,
    Scale,
    Spacing,
    Rotation,
    Shear,
    Border,
    Shadow,
    Blur,
    Animation,
    Style,
}

impl RunKind {
    const ORDER: [(Self, &'static [&'static str]); 17] = [
        (Self::Italic, &["i"]),
        (Self::Bold, &["b"]),
        (Self::Underline, &["u"]),
        (Self::Strikeout, &["s"]),
        (Self::Colour, &["1c", "2c", "3c", "4c"]),
        (Self::Transparency, &["1a", "2a", "3a", "4a"]),
        (Self::Font, &["fn"]),
        (Self::Size, &["fs"]),
        (Self::Scale, &["fscx", "fscy"]),
        (Self::Spacing, &["fsp"]),
        (Self::Rotation, &["frx", "fry", "frz"]),
        (Self::Shear, &["fax", "fay"]),
        (Self::Border, &["xbord", "ybord"]),
        (Self::Shadow, &["xshad", "yshad"]),
        (Self::Blur, &["be", "blur"]),
        (Self::Animation, &["t"]),
        (Self::Style, &["r"]),
    ];

    fn of(run: &TagRun) -> Vec<Self> {
        Self::ORDER
            .iter()
            .filter(|(_, components)| {
                components
                    .iter()
                    .any(|component| run.differs.contains_key(&to_utf16(component)))
            })
            .map(|(kind, _)| *kind)
            .collect()
    }
}

/// The run's own primary colour as `[red, green, blue]`; ASS writes it as `BBGGRR`.
fn run_colour(run: &TagRun) -> Option<[u8; 3]> {
    let written = run
        .differs
        .get(&to_utf16("1c"))
        .filter(|bgr| bgr.len() == 6)?;
    let bgr = u32::from_str_radix(&to_utf8(written), 16).ok()?;
    let [_, blue, green, red] = bgr.to_be_bytes();
    Some([red, green, blue])
}

fn line_run_order(line: &Line) -> Vec<i32> {
    let trans = String::from_utf8_lossy(line.translation());
    for entry in line.extra() {
        if entry.key == RUN_ORDER_KEY.as_bytes()
            && let Ok(val) = std::str::from_utf8(&entry.value)
            && let Some(order) = saved_run_order(val, &trans)
        {
            return order;
        }
    }
    Vec::new()
}

fn with_run_order_extradata(
    base: &[hikari_subtitle::Extradata],
    value: Option<String>,
) -> Vec<hikari_subtitle::Extradata> {
    let mut out: Vec<_> = base
        .iter()
        .filter(|e| e.key != RUN_ORDER_KEY.as_bytes())
        .cloned()
        .collect();
    if let Some(v) = value {
        out.push(hikari_subtitle::Extradata {
            key: RUN_ORDER_KEY.as_bytes().to_vec(),
            value: v.into_bytes(),
        });
    }
    out
}

/// Caret or selection range requested by an editor command (UTF-16 offsets in displayed text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionRequest {
    pub role: EditorTextRole,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone)]
struct DialogSession {
    role: EditorTextRole,
    several: bool,
    ass: bool,
    format: NonAssFormat,
    state: EditorText,
    position: isize,
    had_draft: bool,
    opened: EditorText,
    history_cursor: usize,
    actual_font: FontValues,
    edited_font: FontValues,
    number: i32,
    actual_colour: TagColour,
    edited_colour: TagColour,
    carry_leading: Vec<u8>,
    carry_trailing: Vec<u8>,
}

/// GPUI-free line editor controller driving [`DocumentSession`] with O(1) keystroke updates.
pub struct LineEditorState {
    editable: bool,
    line_lock: Option<LockReason>,
    holds_details: bool,
    options: EditorOptions,
    show_tags: bool,
    show_frames: bool,
    show_as_it_was: bool,
    move_tags: bool,
    timebase: Option<LegacyTimebase>,

    session_serial: Option<SessionSerial>,
    cached_revision: u64,
    cached_version: u64,
    cached_active: Option<LineId>,
    cached_selected_count: usize,

    has_line: bool,
    format: SubtitleFormat,
    translation_mode: bool,
    shown_text: [String; 2],
    raw_text: [String; 2],
    /// The original of a `.hss` karaoke block; `raw_text` is then its syllable text.
    syllables: Option<SyllableText>,
    syntax_runs: [Vec<SyntaxRun>; 2],
    text_state: TextState,
    measures: LineMeasures,
    cps: i32,
    effective_limits: ReadingLimits,
    cps_severity: f64,
    chars_warning: bool,

    time_texts: EditorTimeTexts,
    time_warnings: [bool; 3],
    time_warned: [bool; 3],
    stepped_time: [Option<String>; 3],
    stepped_number: [Option<String>; 4],
    attempted: String,
    active_start_ms: i64,
    active_end_ms: i64,
    margin_texts: [String; 3],
    layer_text: String,
    comment: bool,
    unconfirmed: bool,
    style: String,
    style_index: Option<usize>,
    actor: String,
    effect: String,
    details: LineDetails,
    keeps_details: bool,
    has_details_metadata: bool,
    alignment: i32,
    alignment_mixed: bool,

    styles: Vec<StyleValues>,
    style_names: Vec<String>,
    actors: Vec<String>,
    speakers: Vec<String>,
    effects: Vec<String>,

    as_it_was: Option<Line>,
    dismissed_for: Option<(LineId, Vec<u8>, Vec<u8>)>,
    dismissed_runs: BTreeSet<i32>,
    saved_run_order_draft: Option<Vec<i32>>,
    tag_list: TagListController,
    snippet_walk: SnippetWalk,
    typing_step: Option<ContentId>,
    last_typed: Option<Instant>,
    typing_steps: TypingSteps,
    problem: EditorProblem,
    pending_selection: Option<SelectionRequest>,
    dialog: Option<DialogSession>,
    next_unconfirmed: usize,
    next_untranslated: usize,
}

impl Default for LineEditorState {
    fn default() -> Self {
        Self::new()
    }
}

impl LineEditorState {
    pub fn new() -> Self {
        Self {
            editable: true,
            line_lock: None,
            holds_details: false,
            options: EditorOptions::default(),
            show_tags: true,
            show_frames: false,
            show_as_it_was: false,
            move_tags: true,
            timebase: None,
            session_serial: None,
            cached_revision: u64::MAX,
            cached_version: u64::MAX,
            cached_active: None,
            cached_selected_count: 0,
            has_line: false,
            format: SubtitleFormat::Ass,
            translation_mode: false,
            shown_text: [String::new(), String::new()],
            raw_text: [String::new(), String::new()],
            syllables: None,
            syntax_runs: [Vec::new(), Vec::new()],
            text_state: TextState::Dialogue,
            measures: LineMeasures {
                chars: 0,
                wrap_counts: Vec::new(),
                wraps: String::new(),
                bad_wraps: false,
            },
            cps: 0,
            effective_limits: ReadingLimits::default(),
            cps_severity: 0.0,
            chars_warning: false,
            time_texts: EditorTimeTexts::default(),
            time_warnings: [false; 3],
            time_warned: [false; 3],
            stepped_time: [None, None, None],
            stepped_number: [None, None, None, None],
            attempted: String::new(),
            active_start_ms: 0,
            active_end_ms: 0,
            margin_texts: [String::new(), String::new(), String::new()],
            layer_text: String::new(),
            comment: false,
            unconfirmed: false,
            style: String::new(),
            style_index: None,
            actor: String::new(),
            details: LineDetails::default(),
            keeps_details: false,
            has_details_metadata: false,
            speakers: Vec::new(),
            effect: String::new(),
            alignment: 2,
            alignment_mixed: false,
            styles: Vec::new(),
            style_names: Vec::new(),
            actors: Vec::new(),
            effects: Vec::new(),
            as_it_was: None,
            dismissed_for: None,
            dismissed_runs: BTreeSet::new(),
            saved_run_order_draft: None,
            tag_list: TagListController::new(),
            snippet_walk: SnippetWalk::new(),
            typing_step: None,
            last_typed: None,
            typing_steps: TypingSteps::default(),
            problem: EditorProblem::None,
            pending_selection: None,
            dialog: None,
            next_unconfirmed: 0,
            next_untranslated: 0,
        }
    }

    pub fn set_editable(&mut self, editable: bool) {
        self.editable = editable;
    }

    pub fn set_options(&mut self, options: EditorOptions, session: Option<&DocumentSession>) {
        self.options = options;
        if let Some(session) = session {
            self.effective_limits = reading_limits(session.document(), self.options.limits);
            self.recompute_measures_from_active(session);
        } else {
            self.effective_limits = self.options.limits;
        }
    }

    pub fn options(&self) -> EditorOptions {
        self.options
    }

    pub fn set_show_tags(&mut self, show: bool, session: &DocumentSession) {
        if self.show_tags == show {
            return;
        }
        self.show_tags = show;
        self.sync_active_line_fields(session);
    }

    pub fn show_tags(&self) -> bool {
        self.show_tags
    }

    pub fn set_show_frames(&mut self, show: bool, session: &DocumentSession) {
        if self.show_frames == show {
            return;
        }
        self.show_frames = show;
        self.sync_active_line_fields(session);
    }

    pub fn show_frames(&self) -> bool {
        self.show_frames
    }

    pub fn frames_available(&self) -> bool {
        self.timebase.as_ref().is_some_and(LegacyTimebase::exact)
    }

    pub fn frames_shown(&self) -> bool {
        self.active_timebase().is_some()
    }

    pub fn set_video_timebase(
        &mut self,
        timebase: Option<LegacyTimebase>,
        session: Option<&DocumentSession>,
    ) {
        self.timebase = timebase;
        if let Some(session) = session {
            self.sync_active_line_fields(session);
        }
    }

    pub fn set_show_as_it_was(&mut self, show: bool) {
        self.show_as_it_was = show;
    }

    pub fn show_as_it_was(&self) -> bool {
        self.show_as_it_was
    }

    pub fn set_move_tags(&mut self, on: bool) {
        self.move_tags = on;
    }

    /// Toggles `move_tags`, refreshes displayed translation, and returns the adjusted UTF-16 caret.
    pub fn set_move_tags_in(
        &mut self,
        session: &DocumentSession,
        on: bool,
        caret_utf16: usize,
    ) -> usize {
        if self.move_tags == on {
            return caret_utf16;
        }
        let lead_len = self
            .active_record(session)
            .and_then(|line| {
                let prev = self.move_tags;
                self.move_tags = true;
                let c = self.carry_for_line(&line);
                self.move_tags = prev;
                c
            })
            .map_or(0, |c| c.tags.leading.len());
        self.move_tags = on;
        self.sync_active_line_fields(session);
        if on {
            caret_utf16.saturating_sub(lead_len)
        } else if !self.raw_text[1].is_empty() {
            caret_utf16.saturating_add(lead_len)
        } else {
            caret_utf16
        }
    }

    pub fn move_tags(&self) -> bool {
        self.move_tags
    }

    /// Text sent to the video renderer (translation when non-empty in translation mode, else original).
    pub fn video_text(&self) -> &str {
        if self.translation_mode && !self.raw_text[1].is_empty() {
            &self.raw_text[1]
        } else {
            &self.raw_text[0]
        }
    }

    pub fn tag_list(&self) -> &TagListController {
        &self.tag_list
    }

    pub fn tag_list_mut(&mut self) -> &mut TagListController {
        &mut self.tag_list
    }

    pub fn snippet_walk(&self) -> &SnippetWalk {
        &self.snippet_walk
    }

    pub fn snippet_walk_mut(&mut self) -> &mut SnippetWalk {
        &mut self.snippet_walk
    }

    pub fn has_line(&self) -> bool {
        self.has_line
    }

    pub fn editable(&self) -> bool {
        self.can_edit() && self.has_line
    }

    fn can_edit(&self) -> bool {
        self.editable && self.line_lock.is_none()
    }

    pub fn format(&self) -> SubtitleFormat {
        self.format
    }

    pub fn ass_fields(&self) -> bool {
        matches!(self.format, SubtitleFormat::Ass | SubtitleFormat::PlainText)
    }

    pub fn has_end(&self) -> bool {
        self.format != SubtitleFormat::TmPlayer
    }

    pub fn translation_mode(&self) -> bool {
        self.translation_mode
    }

    pub fn text(&self) -> &str {
        &self.shown_text[0]
    }

    pub fn translation_text(&self) -> &str {
        &self.shown_text[1]
    }

    pub fn raw_text(&self, role: EditorTextRole) -> &str {
        &self.raw_text[role.index()]
    }

    /// The text of `role` as the Line has it: for a `.hss` karaoke block with its `\k` tags.
    pub fn stored_text(&self, role: EditorTextRole) -> &str {
        match self.syllables_in(role) {
            Some(syllables) => syllables.karaoke(),
            None => self.raw_text(role),
        }
    }

    fn syllables_in(&self, role: EditorTextRole) -> Option<&SyllableText> {
        let syllables = self.syllables.as_ref();
        syllables.filter(|_| role == EditorTextRole::Original)
    }

    /// UTF-16 length of the original's leading tags that the translation field leaves out.
    pub fn carried_lead_utf16(&self, session: &DocumentSession, role: EditorTextRole) -> usize {
        if role == EditorTextRole::Original {
            return 0;
        }
        self.active_record(session)
            .filter(|line| !line.translation().is_empty())
            .and_then(|line| self.carry_for_line(&line))
            .map_or(0, |carry| carry.tags.leading.len())
    }

    /// Maps a UTF-16 span of the shown text to the line's stored text.
    pub fn raw_span(
        &self,
        session: &DocumentSession,
        role: EditorTextRole,
        shown: Range<usize>,
    ) -> Range<usize> {
        let lead = self.carried_lead_utf16(session, role);
        let raw = if self.show_tags {
            shown
        } else {
            let projection = project(self.raw_text(role));
            let start = raw_offset(&projection, shown.start, true);
            let end = if shown.is_empty() {
                start
            } else {
                raw_offset(&projection, shown.end, false)
            };
            start..end
        };
        if let Some(syllables) = self.syllables_in(role) {
            return syllables.to_karaoke(raw.start)..syllables.to_karaoke(raw.end);
        }
        raw.start + lead..raw.end + lead
    }

    /// Maps a UTF-16 span of the line's stored text to the shown text.
    pub fn shown_span(
        &self,
        session: &DocumentSession,
        role: EditorTextRole,
        raw: Range<usize>,
    ) -> Range<usize> {
        let raw = match self.syllables_in(role) {
            Some(syllables) => syllables.from_karaoke(raw.start)..syllables.from_karaoke(raw.end),
            None => raw,
        };
        let lead = self.carried_lead_utf16(session, role);
        let text = self.raw_text(role);
        let len = text.encode_utf16().count();
        let start = raw.start.saturating_sub(lead).min(len);
        let end = raw.end.saturating_sub(lead).min(len);
        if self.show_tags {
            return start..end;
        }
        let projection = project(text);
        display_offset(&projection, start)..display_offset(&projection, end)
    }

    pub fn syntax_runs(&self, role: EditorTextRole) -> &[SyntaxRun] {
        &self.syntax_runs[role.index()]
    }

    pub fn text_state(&self) -> TextState {
        self.text_state
    }

    pub fn measures(&self) -> &LineMeasures {
        &self.measures
    }

    pub fn cps(&self) -> i32 {
        self.cps
    }

    pub fn cps_severity(&self) -> f64 {
        self.cps_severity
    }

    pub fn cps_warning(&self) -> bool {
        self.cps_severity > 0.0
    }

    pub fn cps_error(&self) -> bool {
        self.cps_severity >= 1.0
    }

    pub fn chars_warning(&self) -> bool {
        self.chars_warning
    }

    pub fn reading_limits(&self) -> ReadingLimits {
        self.effective_limits
    }

    pub fn start_text(&self) -> &str {
        &self.time_texts.start
    }

    pub fn end_text(&self) -> &str {
        &self.time_texts.end
    }

    pub fn duration_text(&self) -> &str {
        &self.time_texts.duration
    }

    pub fn start_warning(&self) -> bool {
        self.time_warnings[0]
    }

    pub fn end_warning(&self) -> bool {
        self.time_warnings[1]
    }

    pub fn duration_warning(&self) -> bool {
        self.time_warnings[2]
    }

    pub fn time_modified(&self, role: TimeFieldRole) -> bool {
        self.stepped_time[role as usize].is_some()
    }

    pub fn number_modified(&self, role: usize) -> bool {
        role < 4 && self.stepped_number[role].is_some()
    }

    pub fn stepped_times(&self) -> u8 {
        let mut bits = 0u8;
        for (i, slot) in self.stepped_time.iter().enumerate() {
            if slot.is_some() {
                bits |= 1 << i;
            }
        }
        bits
    }

    pub fn stepped_numbers(&self) -> u8 {
        let mut bits = 0u8;
        for (i, slot) in self.stepped_number.iter().enumerate() {
            if slot.is_some() {
                bits |= 1 << i;
            }
        }
        bits
    }

    pub fn stepped_time_text(&self, role: TimeFieldRole) -> Option<&str> {
        self.stepped_time[role as usize].as_deref()
    }

    pub fn stepped_number_text(&self, role: usize) -> Option<&str> {
        self.stepped_number.get(role).and_then(|s| s.as_deref())
    }

    pub fn attempted(&self) -> &str {
        &self.attempted
    }

    pub fn chars_text(&self) -> String {
        let limits = self.effective_limits;
        if !self.has_line {
            return format!("0/{}", limits.line_length * limits.max_lines);
        }
        if self.comment {
            return String::new();
        }
        let mut wraps = format!("{}/", self.measures.wraps);
        if wraps.chars().count() >= 50 {
            let head: String = wraps.chars().take(50).collect();
            wraps = match head.rfind('/') {
                Some(slash) => format!("{}/.../", &head[..slash]),
                None => "/.../".to_owned(),
            };
        }
        format!("{wraps}{}", limits.line_length)
    }

    pub fn cps_text(&self) -> String {
        if !self.has_line {
            return format!("0/{}", self.effective_limits.cps_warning);
        }
        if self.comment {
            return String::new();
        }
        format!("{}/{}", self.cps, self.effective_limits.cps_warning)
    }

    pub fn style_margin_hint(&self, slot: MarginSlot) -> &str {
        let Some(style) = self.style_for_active() else {
            return "";
        };
        let value = match slot {
            MarginSlot::Left => style.margin_left.as_str(),
            MarginSlot::Right => style.margin_right.as_str(),
            MarginSlot::Vertical => style.margin_vertical.as_str(),
        };
        if value.is_empty() || value == "0" {
            ""
        } else {
            value
        }
    }

    pub fn margin_text(&self, slot: MarginSlot) -> &str {
        &self.margin_texts[slot as usize]
    }

    pub fn layer_text(&self) -> &str {
        &self.layer_text
    }

    pub fn comment(&self) -> bool {
        self.comment
    }

    pub fn unconfirmed(&self) -> bool {
        self.unconfirmed
    }

    pub fn style(&self) -> &str {
        &self.style
    }

    pub fn style_index(&self) -> Option<usize> {
        self.style_index
    }

    pub fn style_names(&self) -> &[String] {
        &self.style_names
    }

    pub fn styles(&self) -> &[StyleValues] {
        &self.styles
    }

    pub fn actor(&self) -> &str {
        &self.actor
    }

    pub fn effect(&self) -> &str {
        &self.effect
    }

    /// Whether the file format saves the Line's [`details`](Self::details).
    pub fn keeps_details(&self) -> bool {
        self.keeps_details
    }

    /// Whether any line in the document carries explicit Honya / line-details metadata.
    pub fn has_details_metadata(&self) -> bool {
        self.has_details_metadata
    }

    /// Whether the active Line's details can be changed; a karaoke block has no place for any.
    pub fn details_editable(&self) -> bool {
        self.editable() && self.holds_details
    }

    pub fn details(&self) -> &LineDetails {
        &self.details
    }

    pub fn speakers(&self) -> &[String] {
        &self.speakers
    }

    pub fn actors(&self) -> &[String] {
        &self.actors
    }

    pub fn effects(&self) -> &[String] {
        &self.effects
    }

    pub fn alignment(&self) -> i32 {
        self.alignment
    }

    pub fn alignment_index(&self) -> Option<usize> {
        (1..=9)
            .contains(&self.alignment)
            .then(|| (self.alignment - 1) as usize)
    }

    pub fn alignment_mixed(&self) -> bool {
        self.alignment_mixed
    }

    pub fn time_form(&self) -> TimeFieldForm {
        time_field_form(self.format, self.active_timebase())
    }

    pub fn time_ctrl_form(&self) -> TimeCtrlForm {
        time_ctrl_form(self.format)
    }

    pub fn problem(&self) -> EditorProblem {
        match (self.problem, self.line_lock) {
            (EditorProblem::None, Some(lock)) => EditorProblem::LineLocked(lock),
            (problem, _) => problem,
        }
    }

    pub fn take_selection_request(&mut self) -> Option<SelectionRequest> {
        self.pending_selection.take()
    }

    pub fn changed_since_active(&self) -> bool {
        let Some(orig) = &self.as_it_was else {
            return false;
        };
        orig.text != self.stored_text(EditorTextRole::Original).as_bytes()
            || orig.translation() != self.raw_text[1].as_bytes()
    }

    /// The shown text of `role` when its line became active, word by word against the shown text
    /// now; empty while it is not asked for.
    pub fn as_it_was(&self, role: EditorTextRole) -> Vec<(DiffKind, String)> {
        let Some(was) = self.as_it_was.as_ref().filter(|_| self.show_as_it_was) else {
            return Vec::new();
        };
        let stored = self.edited_form(was, role);
        let before = if self.show_tags {
            to_utf16(&stored)
        } else {
            to_utf16(&project(&stored).text)
        };
        let after = to_utf16(&self.shown_text[role.index()]);
        word_diff(&before, &after)
            .into_iter()
            .map(|part| {
                let source = match part.kind {
                    DiffKind::Removed => &before,
                    DiffKind::Same | DiffKind::Added => &after,
                };
                let text = to_utf8(&source[part.start..part.start + part.length]);
                (part.kind, text)
            })
            .collect()
    }

    /// Whether the original has karaoke timing, which a translation does not take over.
    pub fn karaoke_left_out(&self, session: &DocumentSession) -> bool {
        self.active_record(session)
            .and_then(|line| self.carry_for_line(&line))
            .is_some_and(|carry| carry.tags.karaoke)
    }

    fn carry_for_line(&self, line: &Line) -> Option<CarryInfo> {
        if !self.move_tags || !self.translation_mode {
            return None;
        }
        if self.styles.len() > MAX_TAG_TRANSFER_STYLES
            || line.text.len() > 3 * MAX_TAG_TRANSFER_UNITS
            || line.translation().len() > 3 * MAX_TAG_TRANSFER_UNITS
        {
            return None;
        }
        let style_name = String::from_utf8_lossy(&line.style);
        let base = self
            .styles
            .iter()
            .find(|s| s.name == style_name)
            .or_else(|| self.styles.first());
        let orig_u16 = to_utf16(&String::from_utf8_lossy(&line.text));
        let tags = read_original_tags(&orig_u16, base, &self.styles);
        if tags.drawing || tags.malformed {
            return None;
        }
        let leading = to_utf8(&tags.leading).into_bytes();
        let trailing = to_utf8(&tags.trailing).into_bytes();
        let t = line.translation();
        if !t.is_empty()
            && (t.len() < leading.len() + trailing.len()
                || !t.starts_with(&leading)
                || !t.ends_with(&trailing))
        {
            return None;
        }
        Some(CarryInfo {
            tags,
            leading,
            trailing,
        })
    }

    fn without_carry(&self, line: &Line) -> Line {
        let mut out = line.clone();
        if let Some(c) = self.carry_for_line(line)
            && !out.translation().is_empty()
            && out.translation().len() >= c.leading.len() + c.trailing.len()
            && out.translation().starts_with(&c.leading)
            && out.translation().ends_with(&c.trailing)
        {
            let end = out.translation().len() - c.trailing.len();
            let inner = out.translation()[c.leading.len()..end].to_vec();
            out.set_translation(inner);
        }
        out
    }

    /// The text of `role` in `line` as its field would show it with tags.
    fn edited_form(&self, line: &Line, role: EditorTextRole) -> String {
        match (role, &self.syllables) {
            (EditorTextRole::Original, Some(_)) => {
                let text = String::from_utf8_lossy(&line.text);
                let shown = SyllableText::of(timed_karaoke(line, &text));
                shown.text().to_owned()
            }
            (EditorTextRole::Original, None) => String::from_utf8_lossy(&line.text).into_owned(),
            (EditorTextRole::Translation, _) => self.inner_translation(line),
        }
    }

    fn inner_translation(&self, line: &Line) -> String {
        let stripped = self.without_carry(line);
        String::from_utf8_lossy(stripped.translation()).into_owned()
    }

    fn draft_for_line(&self, tags: &OriginalTags, line: &Line) -> TranslationDraft {
        let full = to_utf16(&String::from_utf8_lossy(line.translation()));
        let drafted = (self.cached_active == Some(line.id))
            .then(|| self.saved_run_order_draft.clone())
            .flatten();
        let order = drafted.unwrap_or_else(|| line_run_order(line));
        if order.is_empty() {
            read_translation(tags, &full, &[])
        } else {
            read_translation_in_order(tags, &full, &order)
        }
    }

    /// The translation of `before` under the tags `after` now has, or `None` when it isn't carried.
    fn carried_translation(&self, before: &Line, after: &Line) -> Option<CarriedTranslation> {
        if before.translation().is_empty() {
            return None;
        }
        let old = self.carry_for_line(before)?;
        let mut draft = self.draft_for_line(&old.tags, before);
        let mut bare = after.clone();
        bare.clear_translation();
        let Some(now) = self.carry_for_line(&bare) else {
            return draft.carried.then(|| CarriedTranslation {
                translation: to_utf8(&draft.body).into_bytes(),
                order: Vec::new(),
                extra: with_run_order_extradata(before.extra(), None),
            });
        };
        let became = match_runs(&old.tags, &now.tags);
        for placement in &mut draft.placements {
            let run = usize::try_from(placement.run - 1).ok();
            placement.run = run.and_then(|run| became.get(run).copied()).unwrap_or(0);
        }
        draft.placements.retain(|placement| placement.run != 0);
        draft.carried = true;
        let mut placed = Vec::new();
        let translation = to_utf8(&compose_translation(&now.tags, &draft, Some(&mut placed)));
        let mut order = run_order(&placed);
        let value = run_order_value(&now.tags, &translation, &order);
        if value.is_none() {
            order.clear();
        }
        Some(CarriedTranslation {
            extra: with_run_order_extradata(before.extra(), value),
            translation: translation.into_bytes(),
            order,
        })
    }

    fn carry_into(&mut self, line: &Line, change: &mut DraftChange) {
        let mut after = line.clone();
        if let Some(ref text) = change.text {
            after.text.clone_from(text);
        }
        if let Some(ref style) = change.style {
            after.style = style.as_slice().into();
        }
        if let Some(carried) = self.carried_translation(line, &after) {
            self.saved_run_order_draft = Some(carried.order).filter(|order| !order.is_empty());
            change.translation = Some(carried.translation);
            change.translation_carried = true;
            change.extra = Some(carried.extra);
        }
    }

    /// `edited`, the original as the field has it, as the Line stores it.
    fn stored_original(
        &mut self,
        session: &DocumentSession,
        active: LineId,
        edited: Vec<u8>,
    ) -> Vec<u8> {
        let committed = session.document().line(active);
        let committed = committed.filter(|_| self.syllables.is_some());
        let Some((was, now)) = committed.zip(self.active_record(session)) else {
            return edited;
        };
        let text = String::from_utf8_lossy(&was.text);
        let was = timed_karaoke(was, &text);
        let edited = String::from_utf8_lossy(&edited);
        let typed = SyllableText::typed(&edited, was, now.start.value, now.end.value);
        let stored = typed.karaoke().as_bytes().to_vec();
        self.syllables = Some(typed);
        stored
    }

    /// The active line's original as syllable text, when a `.hss` karaoke block shows it.
    fn syllables_of(&self, session: &DocumentSession, line: &Line) -> Option<SyllableText> {
        if session.line_lock(line.id) != Some(LockReason::Karaoke)
            || session.edit_lock(line.id).is_some()
        {
            return None;
        }
        let text = String::from_utf8_lossy(&line.text);
        let same_line =
            self.session_serial == Some(session.serial()) && self.cached_active == Some(line.id);
        let typed = self.syllables.as_ref().filter(|_| same_line);
        if let Some(typed) = typed.filter(|typed| typed.karaoke() == text) {
            return Some(typed.clone());
        }
        let committed = session.document().line(line.id);
        let is_committed = |committed: &&SharedLine| committed.text == line.text;
        let line = committed.filter(is_committed).map_or(line, |line| line);
        Some(SyllableText::of(timed_karaoke(line, &text)))
    }

    fn edit_original(
        &mut self,
        session: &mut DocumentSession,
        active: LineId,
        text: Vec<u8>,
    ) -> bool {
        let text = self.stored_original(session, active, text);
        let carries = self.move_tags && self.translation_mode;
        let Some(line) = carries.then(|| self.active_record(session)).flatten() else {
            return session.edit_draft_text(active, text);
        };
        let mut change = DraftChange {
            text: Some(text),
            ..Default::default()
        };
        self.carry_into(&line, &mut change);
        session.edit_draft(active, &change)
    }

    fn suggested_runs_for(
        &self,
        tags: &OriginalTags,
        line: &Line,
        draft: &TranslationDraft,
    ) -> Vec<RunPlacement> {
        let mut out = suggest_placements(tags, draft);
        if self.dismissed_for.as_ref() == Some(&(line.id, line.text.clone(), line.style.to_vec())) {
            out.retain(|p| !self.dismissed_runs.contains(&p.run));
        }
        if out.is_empty() {
            return out;
        }
        let mut accepted = draft.clone();
        let mut runs = Vec::with_capacity(out.len());
        for p in &out {
            place_run(&mut accepted.placements, p.start, p.end, p.run);
            runs.push(p.run);
        }
        if !placement_holds(tags, &accepted, &runs) {
            out.clear();
        }
        out
    }

    /// Computes UI-ready run metadata, placements, and suggestions for the active line.
    pub fn tag_runs(&self, session: &DocumentSession) -> Vec<TagRunInfo> {
        let Some(real) = self.active_record(session) else {
            return Vec::new();
        };
        let Some(c) = self.carry_for_line(&real) else {
            return Vec::new();
        };
        if c.tags.runs.is_empty() {
            return Vec::new();
        }
        let tags = &c.tags;
        let inner_str = self.inner_translation(&real);
        let inner = project(&inner_str);
        let orig_proj = project(&String::from_utf8_lossy(&real.text));
        let lead = tags.leading.len();

        let mut landed = Vec::new();
        let mut suggested = Vec::new();
        let mut body_proj = project("");
        if !real.translation().is_empty() {
            let draft = self.draft_for_line(tags, &real);
            compose_translation(tags, &draft, Some(&mut landed));
            suggested = self.suggested_runs_for(tags, &real, &draft);
            body_proj = project(&to_utf8(&draft.body));
        }
        let in_field = |at: usize, is_start: bool| -> usize {
            let shown = display_offset(&body_proj, at);
            if self.show_tags {
                raw_offset(&inner, shown, is_start)
            } else {
                shown
            }
        };

        let mut out = Vec::with_capacity(tags.runs.len());
        for run in &tags.runs {
            let (original_start, original_end) = if self.show_tags {
                (
                    raw_offset(&orig_proj, run.display_start, true),
                    raw_offset(&orig_proj, run.display_end, false),
                )
            } else {
                (run.display_start, run.display_end)
            };
            let mut start = None;
            let mut end = None;
            for p in &landed {
                if p.run == run.number {
                    let s = p.start.saturating_sub(lead);
                    let e = p.end.saturating_sub(lead);
                    start = Some(if self.show_tags {
                        s
                    } else {
                        display_offset(&inner, s)
                    });
                    end = Some(if self.show_tags {
                        e
                    } else {
                        display_offset(&inner, e)
                    });
                }
            }
            let mut suggested_start = None;
            let mut suggested_end = None;
            for p in &suggested {
                if p.run == run.number {
                    suggested_start = Some(in_field(p.start, true));
                    suggested_end = Some(in_field(p.end, false));
                }
            }
            out.push(TagRunInfo {
                number: run.number,
                text: to_utf8(&run.text),
                kinds: RunKind::of(run),
                colour: run_colour(run),
                italic: run_turns_on(tags, run, "i"),
                bold: run_turns_on(tags, run, "b"),
                underline: run_turns_on(tags, run, "u"),
                strikeout: run_turns_on(tags, run, "s"),
                placed: start.is_some(),
                original_start,
                original_end,
                start,
                end,
                suggested_start,
                suggested_end,
            });
        }
        out
    }

    /// Computes word-level diffs between the original snapshot when the line became active and now.
    pub fn as_it_was_diffs(&self, role: EditorTextRole) -> Vec<DiffPart> {
        let Some(orig) = &self.as_it_was else {
            return Vec::new();
        };
        let before_bytes = match role {
            EditorTextRole::Original => orig.text.as_slice(),
            EditorTextRole::Translation => orig.translation(),
        };
        let before = to_utf16(&String::from_utf8_lossy(before_bytes));
        let after = to_utf16(&self.raw_text[role.index()]);
        word_diff(&before, &after)
    }

    pub fn active_timebase(&self) -> Option<&LegacyTimebase> {
        if self.show_frames {
            self.timebase.as_ref().filter(|tb| tb.exact())
        } else {
            None
        }
    }

    fn non_ass_format(&self) -> NonAssFormat {
        match self.format {
            SubtitleFormat::Srt => NonAssFormat::Srt,
            SubtitleFormat::MicroDvd => NonAssFormat::MicroDvd,
            SubtitleFormat::Mpl2 => NonAssFormat::Mpl2,
            SubtitleFormat::TmPlayer => NonAssFormat::TmPlayer,
            SubtitleFormat::Ass | SubtitleFormat::PlainText => NonAssFormat::Srt,
        }
    }

    /// The active line as it is stored, with what is typed so far.
    pub fn active_record(&self, session: &DocumentSession) -> Option<Line> {
        let active = session.selection().active?;
        if session.draft_line() == Some(active) {
            return session.draft_record();
        }
        session
            .document()
            .line(active)
            .map(|shared| (**shared).clone())
    }

    /// Synchronizes cached editor fields from `session`; only rebuilds document-wide lists when revision changes.
    /// Forgets the document and its line; the user's options and the video's timebase stay.
    pub fn close_document(&mut self) {
        *self = Self {
            editable: self.editable,
            options: self.options,
            effective_limits: self.options.limits,
            show_tags: self.show_tags,
            show_frames: self.show_frames,
            show_as_it_was: self.show_as_it_was,
            move_tags: self.move_tags,
            timebase: self.timebase.take(),
            ..Self::new()
        };
    }

    pub fn reload_from_session(&mut self, session: &DocumentSession) {
        let serial = session.serial();
        let revision = session.revision();
        let version = session.version();
        let active = session.selection().active;
        let selected_count = session.selection().selected.len();

        let doc_changed = self.session_serial != Some(serial) || self.cached_revision != revision;
        if doc_changed {
            self.rebuild_document_caches(session);
        }

        let line_switched = self.session_serial != Some(serial) || self.cached_active != active;
        if line_switched {
            self.as_it_was = active
                .and_then(|id| session.document().line(id))
                .map(|shared| (**shared).clone());
            self.dismissed_for = None;
            self.dismissed_runs.clear();
            self.saved_run_order_draft = None;
            self.time_warnings = [false; 3];
            self.time_warned = [false; 3];
            self.drop_stepped();
            self.attempted.clear();
            self.problem = unfinished_edit_problem(session);
            self.tag_list.close();
            self.snippet_walk.end();
        }

        if doc_changed
            || line_switched
            || self.cached_version != version
            || self.cached_selected_count != selected_count
        {
            self.sync_active_line_fields(session);
        }

        self.session_serial = Some(serial);
        self.cached_revision = revision;
        self.cached_version = version;
        self.cached_active = active;
        self.cached_selected_count = selected_count;
    }

    fn rebuild_document_caches(&mut self, session: &DocumentSession) {
        let doc = session.document();
        self.format = doc.parts().format;
        self.translation_mode = doc
            .script_info(b"TLMode")
            .is_some_and(|v| v.eq_ignore_ascii_case(b"yes"));
        self.effective_limits = reading_limits(doc, self.options.limits);
        self.styles = decode_styles(doc);
        let mut names: Vec<String> = self.styles.iter().map(|s| s.name.clone()).collect();
        names.sort_by_key(|a| a.to_ascii_lowercase());
        names.dedup();
        self.style_names = names;

        let mut actor_set = BTreeSet::new();
        let mut effect_set = BTreeSet::new();
        for line in doc.lines() {
            if !line.actor.is_empty()
                && let Ok(s) = std::str::from_utf8(&line.actor)
            {
                actor_set.insert(s.to_owned());
            }
            if !line.effect.is_empty()
                && let Ok(s) = std::str::from_utf8(&line.effect)
            {
                effect_set.insert(s.to_owned());
            }
        }
        self.actors = actor_set.into_iter().collect();
        self.keeps_details = doc.keeps_line_details();
        self.has_details_metadata =
            self.keeps_details && doc.lines().any(|line| !line.details.is_empty());
        self.speakers = if self.keeps_details {
            speakers(doc)
        } else {
            Vec::new()
        };
        self.effects = effect_set.into_iter().collect();
    }

    fn sync_active_line_fields(&mut self, session: &DocumentSession) {
        let active = session.selection().active;
        self.line_lock = active.and_then(|line| session.edit_lock(line));
        self.holds_details =
            self.keeps_details && active.is_some_and(|line| session.line_lock(line).is_none());
        let Some(line) = self.active_record(session) else {
            self.has_line = false;
            self.syllables = None;
            self.shown_text[0].clear();
            self.shown_text[1].clear();
            self.raw_text[0].clear();
            self.raw_text[1].clear();
            self.syntax_runs[0].clear();
            self.syntax_runs[1].clear();
            self.measures = LineMeasures {
                chars: 0,
                wrap_counts: Vec::new(),
                wraps: String::new(),
                bad_wraps: false,
            };
            self.cps = 0;
            self.cps_severity = 0.0;
            self.chars_warning = false;
            self.time_texts = EditorTimeTexts::default();
            self.margin_texts = [String::new(), String::new(), String::new()];
            self.layer_text.clear();
            self.comment = false;
            self.unconfirmed = false;
            self.style.clear();
            self.style_index = None;
            self.actor.clear();
            self.details = LineDetails::default();
            self.effect.clear();
            self.alignment = 2;
            self.alignment_mixed = false;
            return;
        };

        self.has_line = true;
        self.comment = line.comment;
        self.unconfirmed = line.unconfirmed;
        self.layer_text = line
            .layer
            .value
            .clamp(LAYER_RANGE.from, LAYER_RANGE.to)
            .to_string();
        self.margin_texts[0] = line.margin_left.value.to_string();
        self.margin_texts[1] = line.margin_right.value.to_string();
        self.margin_texts[2] = line.margin_vertical.value.to_string();
        self.style = String::from_utf8_lossy(&line.style).into_owned();
        self.style_index = self.style_names.iter().position(|s| s == &self.style);
        self.actor = String::from_utf8_lossy(&line.actor).into_owned();
        self.details = LineDetails::clone(&line.details);
        self.effect = String::from_utf8_lossy(&line.effect).into_owned();

        let style_align = self.style_alignment(&self.style);
        self.alignment = legacy_alignment(&line, style_align);
        self.alignment_mixed = self.compute_alignment_mixed(session, self.alignment);

        self.time_texts = editor_time_texts(&line, self.format, self.active_timebase());
        self.syllables = self.syllables_of(session, &line);
        self.raw_text[0] = match &self.syllables {
            Some(syllables) => syllables.text().to_owned(),
            None => String::from_utf8_lossy(&line.text).into_owned(),
        };
        self.raw_text[1] = String::from_utf8_lossy(line.translation()).into_owned();
        let committed_effect = session
            .document()
            .line(line.id)
            .map(|l| String::from_utf8_lossy(&l.effect))
            .unwrap_or_default();
        self.text_state = text_state(self.comment, &committed_effect);

        for role in [EditorTextRole::Original, EditorTextRole::Translation] {
            let idx = role.index();
            let field_raw = if role == EditorTextRole::Translation {
                self.inner_translation(&line)
            } else {
                self.raw_text[idx].clone()
            };
            self.shown_text[idx] = if self.show_tags {
                field_raw
            } else {
                project(&field_raw).text
            };
            self.update_syntax_runs(role);
        }

        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        self.update_measures_for_times(start_ms, end_ms);
    }

    fn style_alignment(&self, name: &str) -> i32 {
        self.styles
            .iter()
            .find(|s| s.name == name)
            .and_then(|s| s.alignment.parse::<i32>().ok())
            .unwrap_or(2)
    }

    fn compute_alignment_mixed(&self, session: &DocumentSession, shown: i32) -> bool {
        let selected = session.edited_together();
        if selected.len() <= 1 {
            return false;
        }
        let doc = session.document();
        for id in selected {
            let Some(line) = doc.line(id) else {
                continue;
            };
            let style_name = String::from_utf8_lossy(&line.style);
            let a = legacy_alignment(line, self.style_alignment(&style_name));
            if a != shown {
                return true;
            }
        }
        false
    }

    fn update_syntax_runs(&mut self, role: EditorTextRole) {
        let idx = role.index();
        if self.show_tags && self.ass_fields() {
            colour_runs_into(
                &self.shown_text[idx],
                self.text_state,
                &mut self.syntax_runs[idx],
            );
        } else {
            self.syntax_runs[idx].clear();
        }
    }

    fn measure_options(&self) -> MeasureOptions {
        MeasureOptions {
            all_chars_for_cps: self.options.all_chars_for_cps,
            all_chars_for_wraps: self.options.all_chars_for_wraps,
            line_length: self.effective_limits.line_length.max(0) as usize,
            max_lines: self.effective_limits.max_lines.max(0) as usize,
        }
    }

    fn update_measures_for_times(&mut self, start_ms: i64, end_ms: i64) {
        self.active_start_ms = start_ms;
        self.active_end_ms = end_ms;
        let active_text = if self.translation_mode && !self.raw_text[1].is_empty() {
            &self.raw_text[1]
        } else if let Some(syllables) = &self.syllables {
            syllables.drawn()
        } else {
            &self.raw_text[0]
        };
        self.measures = measure_line(active_text, self.format, self.measure_options());
        self.cps = legacy_cps(self.measures.chars, start_ms, end_ms);
        self.cps_severity = cps_severity(&self.effective_limits, self.cps);
        self.chars_warning = self.measures.bad_wraps;
    }

    fn recompute_measures_from_active(&mut self, session: &DocumentSession) {
        if let Some(line) = self.active_record(session) {
            let start_ms = line.start.value.microseconds() / 1000;
            let end_ms = line.end.value.microseconds() / 1000;
            self.update_measures_for_times(start_ms, end_ms);
        }
    }

    /// O(1) keystroke handler for the original text field.
    pub fn text_edited(
        &mut self,
        session: &mut DocumentSession,
        new_text: &str,
        caret_utf16: usize,
    ) -> bool {
        self.edit_as_step(session, |state, session| {
            state.edit_text_role(session, EditorTextRole::Original, new_text, caret_utf16)
        })
    }

    /// O(1) keystroke handler for the translation text field.
    pub fn translation_edited(
        &mut self,
        session: &mut DocumentSession,
        new_text: &str,
        caret_utf16: usize,
    ) -> bool {
        self.edit_as_step(session, |state, session| {
            state.edit_text_role(session, EditorTextRole::Translation, new_text, caret_utf16)
        })
    }

    fn edit_text_role(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        new_text: &str,
        _caret_utf16: usize,
    ) -> bool {
        if !self.editable() {
            self.problem = if session.is_read_only() {
                EditorProblem::ReadOnly
            } else if self.line_lock.is_some() {
                EditorProblem::None
            } else {
                EditorProblem::Protected
            };
            return false;
        }
        let Some(active_id) = session.selection().active else {
            return false;
        };
        let Some(active_line) = self.active_record(session) else {
            return false;
        };
        let idx = role.index();
        let carry_before = self.carry_for_line(&active_line);
        let base_raw = if role == EditorTextRole::Translation {
            self.inner_translation(&active_line)
        } else {
            self.raw_text[idx].clone()
        };
        let next_inner = if self.show_tags {
            new_text.to_owned()
        } else {
            let proj = project(&base_raw);
            let old_u16 = to_utf16(&proj.text);
            let new_u16 = to_utf16(new_text);
            let mut prefix = 0;
            while prefix < old_u16.len()
                && prefix < new_u16.len()
                && old_u16[prefix] == new_u16[prefix]
            {
                prefix += 1;
            }
            let mut old_end = old_u16.len();
            let mut new_end = new_u16.len();
            while old_end > prefix
                && new_end > prefix
                && old_u16[old_end - 1] == new_u16[new_end - 1]
            {
                old_end -= 1;
                new_end -= 1;
            }
            let inserted = to_utf8(&new_u16[prefix..new_end]);
            let bounds = grapheme_boundaries_utf16(&proj.text);
            match mapped_replace(&base_raw, prefix, old_end, &inserted, &bounds) {
                Ok(raw) => raw,
                Err(refusal) => {
                    self.reload_from_session(session);
                    self.problem = EditorProblem::ProtectedSpanEdit(refusal);
                    self.attempted = new_text.to_owned();
                    return false;
                }
            }
        };

        let mut next_raw = next_inner.clone();
        let mut next_extradata: Option<Vec<hikari_subtitle::Extradata>> = None;

        if role == EditorTextRole::Translation
            && let Some(ref c) = carry_before
        {
            if next_inner.is_empty() {
                next_raw.clear();
                self.saved_run_order_draft = None;
            } else if !self.show_tags && !active_line.translation().is_empty() {
                let mut draft = self.draft_for_line(&c.tags, &active_line);
                let old_body_proj = project(&to_utf8(&draft.body));
                let old_u16 = to_utf16(&old_body_proj.text);
                let new_u16 = to_utf16(new_text);
                let mut p = 0;
                while p < old_u16.len() && p < new_u16.len() && old_u16[p] == new_u16[p] {
                    p += 1;
                }
                let mut oe = old_u16.len();
                let mut ne = new_u16.len();
                while oe > p && ne > p && old_u16[oe - 1] == new_u16[ne - 1] {
                    oe -= 1;
                    ne -= 1;
                }
                let raw_start = raw_offset(&old_body_proj, p, true).min(draft.body.len());
                let raw_end = if p == oe {
                    raw_start
                } else {
                    raw_offset(&old_body_proj, oe, false)
                        .min(draft.body.len())
                        .max(raw_start)
                };
                let inserted_u16 = &new_u16[p..ne];
                let mut new_body = Vec::with_capacity(
                    draft.body.len() - (raw_end - raw_start) + inserted_u16.len(),
                );
                new_body.extend_from_slice(&draft.body[..raw_start]);
                new_body.extend_from_slice(inserted_u16);
                new_body.extend_from_slice(&draft.body[raw_end..]);
                shift_placements(
                    &mut draft.placements,
                    raw_start,
                    raw_end - raw_start,
                    inserted_u16.len(),
                );
                draft.body = new_body;
                keep_held_placements(&c.tags, &mut draft);
                let composed_u16 = compose_translation(&c.tags, &draft, None);
                next_raw = to_utf8(&composed_u16);
                let order = run_order(&draft.placements);
                let order_val = run_order_value(&c.tags, &next_raw, &order);
                self.saved_run_order_draft = order_val.as_ref().map(|_| order);
                next_extradata = Some(with_run_order_extradata(active_line.extra(), order_val));
            } else {
                let mut full =
                    Vec::with_capacity(c.leading.len() + next_inner.len() + c.trailing.len());
                full.extend_from_slice(&c.leading);
                full.extend_from_slice(next_inner.as_bytes());
                full.extend_from_slice(&c.trailing);
                next_raw = String::from_utf8_lossy(&full).into_owned();
                let order = self
                    .saved_run_order_draft
                    .clone()
                    .unwrap_or_else(|| line_run_order(&active_line));
                if !order.is_empty() {
                    let order_val = run_order_value(&c.tags, &next_raw, &order);
                    self.saved_run_order_draft = order_val.as_ref().map(|_| order);
                    next_extradata = Some(with_run_order_extradata(active_line.extra(), order_val));
                }
            }
        }

        let bytes = next_raw.as_bytes().to_vec();
        let ok = match role {
            EditorTextRole::Original => self.edit_original(session, active_id, bytes),
            EditorTextRole::Translation => {
                let change = DraftChange {
                    translation: Some(bytes),
                    extra: next_extradata,
                    ..Default::default()
                };
                session.edit_draft(active_id, &change)
            }
        };
        if !ok {
            self.problem = refused(session, CommandRefusal::Invalid);
            return false;
        }

        self.problem = EditorProblem::None;
        self.sync_active_line_fields(session);
        self.cached_version = session.version();
        true
    }

    pub fn clear_time_warnings(&mut self) {
        self.time_warnings = [false; 3];
    }

    pub fn drop_stepped(&mut self) {
        self.stepped_time = [None, None, None];
        self.stepped_number = [None, None, None, None];
    }

    pub fn apply_stepped(&mut self, session: &mut DocumentSession) -> bool {
        let times = std::mem::take(&mut self.stepped_time);
        let numbers = std::mem::take(&mut self.stepped_number);
        let mut any = false;
        if let Some(layer) = numbers[0].as_deref() {
            any |= self.set_layer(session, layer);
        }
        if let Some(start) = times[TimeFieldRole::Start as usize].as_deref() {
            any |= self.set_time(session, TimeFieldRole::Start, start);
        }
        if let Some(end) = times[TimeFieldRole::End as usize].as_deref() {
            any |= self.set_time(session, TimeFieldRole::End, end);
        }
        if let Some(duration) = times[TimeFieldRole::Duration as usize].as_deref() {
            any |= self.set_time(session, TimeFieldRole::Duration, duration);
        }
        for (i, slot) in [MarginSlot::Left, MarginSlot::Right, MarginSlot::Vertical]
            .into_iter()
            .enumerate()
        {
            if let Some(margin) = numbers[i + 1].as_deref() {
                any |= self.set_margin(session, slot, margin);
            }
        }
        any
    }

    /// Commits any pending stepped fields or draft as one undo step.
    pub fn commit(&mut self, session: &mut DocumentSession) -> bool {
        self.typing_step = None;
        self.last_typed = None;
        self.clear_time_warnings();
        self.apply_stepped(session);
        let pending = session.draft_line().is_some();
        let sent = self.send_draft(session, false, None);
        self.reload_from_session(session);
        pending && sent
    }

    /// Writes the pending edit to every selected line; false when it is invalid and stays pending.
    fn send_draft(
        &mut self,
        session: &mut DocumentSession,
        leaving: bool,
        amending: Option<ContentId>,
    ) -> bool {
        let mut companion = |before: &Line, after: &mut Line| {
            if let Some(carried) = self.carried_translation(before, after) {
                after.set_translation(carried.translation);
                after.set_extra(carried.extra);
            }
        };
        session.commit_draft_to_selected(b"Edit Line", leaving, Some(&mut companion), amending);
        if session.draft_line().is_some() {
            if let Some(problem) = session.draft_problem() {
                self.problem = EditorProblem::InvalidDraft(problem);
            }
            return false;
        }
        self.problem = EditorProblem::None;
        self.attempted.clear();
        true
    }

    /// Commits pending changes without moving to the next line.
    pub fn apply_changes(&mut self, session: &mut DocumentSession) -> bool {
        self.commit(session)
    }

    /// Commits from a metadata or time field, advancing unless `dont_advance_on_times` holds.
    pub fn commit_from_field(
        &mut self,
        session: &mut DocumentSession,
        from_time_field: bool,
    ) -> bool {
        if from_time_field && self.options.dont_advance_on_times {
            return self.commit(session);
        }
        self.next_line(session, true)
    }

    /// Writes the pending edit and goes to the nearest shown line after the active one, or before it
    /// when `forward` is false. Adds a line at the end when no shown line follows. The kanji and
    /// translation of a karaoke block are passed over, unless one of them is active.
    pub fn next_line(&mut self, session: &mut DocumentSession, forward: bool) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        self.typing_step = None;
        self.last_typed = None;
        self.clear_time_warnings();
        self.apply_stepped(session);
        let last = session.document().lines().last().map(|line| line.id);
        if session.draft_line().is_some() && !self.send_draft(session, last != Some(active), None) {
            self.reload_from_session(session);
            return false;
        }
        let from_part = is_karaoke_part(session, active);
        let shown = |line: &&SharedLine| {
            line.visibility != LineVisibility::Hidden
                && (from_part || !is_karaoke_part(session, line.id))
        };
        let next = {
            let document = session.document();
            if forward {
                let mut after = document
                    .lines()
                    .skip_while(|line| line.id != active)
                    .skip(1);
                after.find(shown).map(|line| line.id)
            } else {
                let before = document.lines().take_while(|line| line.id != active);
                before.filter(shown).last().map(|line| line.id)
            }
        };
        match next {
            Some(line) => self.show_line(session, line),
            None => forward && self.append_line(session),
        }
    }

    fn show_line(&mut self, session: &mut DocumentSession, line: LineId) -> bool {
        let shown = session.move_selection(Selection::single(line));
        self.reload_from_session(session);
        self.problem = unfinished_edit_problem(session);
        shown
    }

    fn append_line(&mut self, session: &mut DocumentSession) -> bool {
        let document = session.document();
        let Some(last) = document.lines().last() else {
            return false;
        };
        let last_id = last.id;
        let shown = document
            .lines()
            .filter(|line| line.visibility != LineVisibility::Hidden)
            .filter(|line| !is_karaoke_part(session, line.id))
            .last();
        let copied = shown.unwrap_or(last);
        let end = copied.end.value.microseconds().saturating_add(5_000_000);
        let mut next = (**copied).clone();
        next.text.clear();
        next.clear_translation();
        next.visibility = LineVisibility::Visible;
        next.start = untyped_time(copied.end.value);
        next.end = untyped_time(DocumentTime::from_microseconds(end));
        if document.parts().format == SubtitleFormat::MicroDvd {
            next.set_start_frame(copied.end_frame());
            next.set_end_frame(
                micro_dvd_field_time(end / 1000, document.parts().frame_rate)
                    .map(|time| time.frame),
            );
        }
        next.change_version = session.next_change_version();
        let next = SharedLine::new(next);
        let mut added = None;
        let result = session.run(Command::new(
            b"Append Line".to_vec(),
            session.revision(),
            BTreeSet::from([last_id]),
            false,
            |document| {
                added = document.insert_line_after(last_id, &next);
                added.is_some()
            },
        ));
        match (result, added) {
            (Ok(()), Some(added)) => self.show_line(session, added),
            (Err(refusal), _) => {
                self.problem = refused(session, refusal);
                false
            }
            (Ok(()), None) => false,
        }
    }

    /// Runs `edit` as one step that [`undo_typing`](Self::undo_typing) takes back.
    pub fn edit_as_step(
        &mut self,
        session: &mut DocumentSession,
        edit: impl FnOnce(&mut Self, &mut DocumentSession) -> bool,
    ) -> bool {
        let mut steps = std::mem::take(&mut self.typing_steps);
        let edited = steps.run(session, |session| edit(self, session));
        self.typing_steps = steps;
        edited
    }

    pub fn can_undo_typing(&self, session: &DocumentSession) -> bool {
        self.typing_steps.can_undo(session)
    }

    pub fn can_redo_typing(&self, session: &DocumentSession) -> bool {
        self.typing_steps.can_redo(session)
    }

    pub fn clear_typing_steps(&mut self) {
        self.typing_steps.clear();
    }

    /// Puts the active line's texts back as they were before the last step; `false` when it has none.
    pub fn undo_typing(&mut self, session: &mut DocumentSession) -> bool {
        self.typing_steps.undo(session) && self.show_restored_texts(session)
    }

    pub fn redo_typing(&mut self, session: &mut DocumentSession) -> bool {
        self.typing_steps.redo(session) && self.show_restored_texts(session)
    }

    fn show_restored_texts(&mut self, session: &DocumentSession) -> bool {
        self.saved_run_order_draft = None;
        self.problem = EditorProblem::None;
        self.attempted.clear();
        self.reload_from_session(session);
        true
    }

    /// Starts a new typing burst when the last key is over [`TYPING_BURST_GAP_MS`] ago.
    pub fn note_typed(&mut self, now: Instant) {
        let gap = Duration::from_millis(TYPING_BURST_GAP_MS);
        if self
            .last_typed
            .is_none_or(|last| now.saturating_duration_since(last) > gap)
        {
            self.typing_step = None;
        }
        self.last_typed = Some(now);
    }

    /// Writes what was typed; every write of one typing burst amends the same undo step.
    pub fn commit_typing(&mut self, session: &mut DocumentSession) -> bool {
        if session.draft_line().is_none() {
            return false;
        }
        let before = session.content_id();
        let sent = self.send_draft(session, false, self.typing_step);
        if session.content_id() != before {
            self.typing_step = Some(session.content_id());
        }
        self.reload_from_session(session);
        sent
    }

    /// Discards the active draft and restores committed line fields.
    pub fn discard(&mut self, session: &mut DocumentSession) {
        self.typing_step = None;
        self.last_typed = None;
        self.clear_time_warnings();
        self.drop_stepped();
        self.attempted.clear();
        self.problem = EditorProblem::None;
        session.discard_draft();
        self.reload_from_session(session);
    }

    /// Reverts original and translation text back to what they were when the line became active.
    pub fn revert_line(&mut self, session: &mut DocumentSession) -> bool {
        let Some(orig) = self.as_it_was.clone() else {
            return false;
        };
        if !self.changed_since_active() {
            self.problem = EditorProblem::NothingToRevert;
            return false;
        }
        self.discard(session);
        let Some(now) = session.document().line(orig.id) else {
            return false;
        };
        if now.text == orig.text && now.translation() == orig.translation() {
            return true;
        }
        let rev = session.revision();
        let mut touches = BTreeSet::new();
        touches.insert(orig.id);
        let orig_id = orig.id;
        let orig_trans = orig.translation().to_vec();
        let orig_text = orig.text;
        let res = session.run(Command::new(
            b"Reverting the line".to_vec(),
            rev,
            touches,
            false,
            move |doc| {
                let Some(shared) = doc.line(orig_id) else {
                    return false;
                };
                let mut next = (**shared).clone();
                next.text = orig_text;
                next.set_translation(orig_trans);
                next.edited = true;
                doc.replace_line(next.into())
            },
        ));
        match res {
            Ok(()) => {
                self.problem = EditorProblem::None;
                self.reload_from_session(session);
                true
            }
            Err(err) => {
                self.problem = refused(session, err);
                false
            }
        }
    }

    /// Inserts the active line's original `as_it_was` text at `[start, end)` in `role`.
    pub fn insert_as_it_was(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        let Some(orig) = self.as_it_was.clone() else {
            return false;
        };
        let inserted = self.edited_form(&orig, role);
        let ins_u16 = to_utf16(&inserted);
        let shown_u16 = to_utf16(&self.shown_text[role.index()]);
        let a = selection_start.min(selection_end).min(shown_u16.len());
        let b = selection_start.max(selection_end).min(shown_u16.len());
        let mut next = Vec::with_capacity(shown_u16.len() - (b - a) + ins_u16.len());
        next.extend_from_slice(&shown_u16[..a]);
        next.extend_from_slice(&ins_u16);
        next.extend_from_slice(&shown_u16[b..]);
        let caret = a + ins_u16.len();
        let next_str = to_utf8(&next);
        if !self.edit_text_role(session, role, &next_str, caret) {
            return false;
        }
        self.pending_selection = Some(SelectionRequest {
            role,
            start: caret,
            end: caret,
        });
        true
    }

    /// Replaces the selection in the shown text with how many milliseconds `video_ms` lies after
    /// the line's start (or before its end), when the video time is inside the line.
    pub fn insert_time_difference(
        &mut self,
        session: &mut DocumentSession,
        from_end: bool,
        video_ms: i64,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        if !self.editable() {
            return false;
        }
        let Some(line) = self.active_record(session) else {
            return false;
        };
        let start = line.start.value.microseconds() / 1000;
        let end = line.end.value.microseconds() / 1000;
        if video_ms < start || video_ms > end {
            return false;
        }
        let zero_it = |ms: i64| ms / 10 * 10;
        let diff = if from_end {
            (video_ms - zero_it(end)).abs()
        } else {
            video_ms - zero_it(start)
        };
        let role = if self.translation_mode {
            EditorTextRole::Translation
        } else {
            EditorTextRole::Original
        };
        let number = to_utf16(&diff.to_string());
        let shown = to_utf16(&self.shown_text[role.index()]);
        let from = selection_start.min(selection_end).min(shown.len());
        let to = selection_start.max(selection_end).min(shown.len());
        let mut next = Vec::with_capacity(shown.len() + number.len());
        next.extend_from_slice(&shown[..from]);
        next.extend_from_slice(&number);
        next.extend_from_slice(&shown[to..]);
        let caret = from + number.len();
        let next_str = to_utf8(&next);
        self.edit_text_role(session, role, &next_str, caret);
        if self.shown_text[role.index()] != next_str {
            return false;
        }
        self.pending_selection = Some(SelectionRequest {
            role,
            start: caret,
            end: caret,
        });
        true
    }

    /// Returns whether the active line can be split into two non-empty lines at `caret_utf16`.
    pub fn can_split_here(&self, role: EditorTextRole, caret_utf16: usize) -> bool {
        if role != EditorTextRole::Original || !self.editable() {
            return false;
        }
        let text = to_utf16(self.stored_text(role));
        self.split_place(caret_utf16)
            .is_some_and(|(at, _)| split_text_at(&text, at).is_some())
    }

    /// Where a split of the original at the caret is in its stored text. A karaoke block splits only between syllables,
    /// at the time in milliseconds that the second one starts.
    fn split_place(&self, caret_utf16: usize) -> Option<(usize, Option<i64>)> {
        let raw_pos = if self.show_tags {
            caret_utf16
        } else {
            let proj = project(&self.raw_text[0]);
            raw_offset(&proj, caret_utf16, true)
        };
        let Some(syllables) = &self.syllables else {
            return Some((raw_pos, None));
        };
        let cut = syllables.cut_at(raw_pos)?;
        let from_start = i64::try_from(cut.offset_cs).ok()? * 10;
        Some((cut.at, Some(self.active_start_ms + from_start)))
    }

    /// Splits the active line at `caret_utf16` into two lines as one `"Splitting lines"` undo step.
    pub fn split_line_here(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        caret_utf16: usize,
        mode: SplitTimeMode,
    ) -> bool {
        if role != EditorTextRole::Original || !self.editable() {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some((raw_pos, sung_ms)) = self.split_place(caret_utf16) else {
            self.problem = EditorProblem::NothingToSplit;
            return false;
        };
        let (times, tb, video_ms) = match mode {
            SplitTimeMode::Estimate => match sung_ms {
                Some(ms) => (SplitTimes::AtSyllable, GridTimebase::default(), ms),
                None => (SplitTimes::Estimate, GridTimebase::default(), 0),
            },
            SplitTimeMode::Keep => (SplitTimes::Keep, GridTimebase::default(), 0),
            SplitTimeMode::AtVideoMs(ms) => {
                let Some(tb) = self.timebase.as_ref() else {
                    return false;
                };
                (
                    SplitTimes::Video,
                    GridTimebase::new(tb.timecodes().to_vec(), f64::from(tb.fps())),
                    ms,
                )
            }
        };
        if session.draft_line().is_some() && !self.commit(session) {
            return false;
        }
        match split_at_cursor(session, active, raw_pos, times, &tb, video_ms) {
            Ok(()) => {
                session.set_selection(Selection::single(active));
                self.problem = EditorProblem::None;
                self.reload_from_session(session);
                true
            }
            Err(CommandRefusal::Invalid) => {
                self.problem = EditorProblem::NothingToSplit;
                false
            }
            Err(err) => {
                self.problem = refused(session, err);
                false
            }
        }
    }

    pub fn set_comment(&mut self, session: &mut DocumentSession, comment: bool) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let change = DraftChange {
            comment: Some(comment),
            ..Default::default()
        };
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.commit(session) || session.draft_line().is_none()
    }

    pub fn choose_style(&mut self, session: &mut DocumentSession, style: &str) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let mut change = DraftChange {
            style: Some(style.as_bytes().to_vec()),
            ..Default::default()
        };
        if let Some(line) = self.active_record(session) {
            self.carry_into(&line, &mut change);
        }
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.commit(session) || session.draft_line().is_none()
    }

    pub fn set_actor(&mut self, session: &mut DocumentSession, actor: &str) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let sanitized: String = actor.chars().filter(|&c| c != ',').collect();
        let change = DraftChange {
            actor: Some(sanitized.into_bytes()),
            ..Default::default()
        };
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Changes the pending edit's details; nothing in a format that doesn't keep any.
    pub fn set_details(&mut self, session: &mut DocumentSession, details: DetailsChange) -> bool {
        let Some(active) = session.selection().active.filter(|_| self.holds_details) else {
            return false;
        };
        let change = DraftChange {
            details,
            ..Default::default()
        };
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    pub fn choose_details(
        &mut self,
        session: &mut DocumentSession,
        details: DetailsChange,
    ) -> bool {
        self.set_details(session, details)
            && (self.commit(session) || session.draft_line().is_none())
    }

    pub fn set_effect(&mut self, session: &mut DocumentSession, effect: &str) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let sanitized: String = effect.chars().filter(|&c| c != ',').collect();
        let change = DraftChange {
            effect: Some(sanitized.into_bytes()),
            ..Default::default()
        };
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    pub fn choose_actor(&mut self, session: &mut DocumentSession, actor: &str) -> bool {
        if !self.set_actor(session, actor) {
            return false;
        }
        self.commit(session) || session.draft_line().is_none()
    }

    pub fn choose_effect(&mut self, session: &mut DocumentSession, effect: &str) -> bool {
        if !self.set_effect(session, effect) {
            return false;
        }
        self.commit(session) || session.draft_line().is_none()
    }

    pub fn set_layer(&mut self, session: &mut DocumentSession, text: &str) -> bool {
        let Some(value) = layer_value(text) else {
            return false;
        };
        let Some(active) = session.selection().active else {
            return false;
        };
        let clamped = value.clamp(LAYER_RANGE.from, LAYER_RANGE.to);
        let change = DraftChange {
            layer: Some(clamped),
            ..Default::default()
        };
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    pub fn set_margin(
        &mut self,
        session: &mut DocumentSession,
        slot: MarginSlot,
        text: &str,
    ) -> bool {
        let Ok(value) = text.trim().parse::<i64>() else {
            if session.invalid_commit_policy() == InvalidCommitPolicy::Block {
                self.problem = EditorProblem::MarginNotWhole;
                self.attempted = text.to_owned();
            }
            return false;
        };
        let Some(active) = session.selection().active else {
            return false;
        };
        let clamped = value.clamp(MARGIN_RANGE.from, MARGIN_RANGE.to);
        let mut change = DraftChange::default();
        match slot {
            MarginSlot::Left => change.margin_left = Some(clamped),
            MarginSlot::Right => change.margin_right = Some(clamped),
            MarginSlot::Vertical => change.margin_vertical = Some(clamped),
        }
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Parses and stages a time edit for Start, End, or Duration.
    pub fn set_time(
        &mut self,
        session: &mut DocumentSession,
        role: TimeFieldRole,
        text: &str,
    ) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some(line) = self.active_record(session) else {
            return false;
        };
        let rate = session.document().parts().frame_rate;
        let Some(parsed) = typed_time(text, role, self.format, rate, self.active_timebase()) else {
            self.attempted = text.to_owned();
            self.problem = EditorProblem::InvalidTime(role);
            return false;
        };
        self.stepped_time[role as usize] = None;
        let mut change = DraftChange::default();
        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        match role {
            TimeFieldRole::Start => {
                if parsed.time_resolved {
                    let ms = field_precision_time(self.format, parsed.ms);
                    change.start = Some(DocumentTime::from_microseconds(ms * 1000));
                    if let Some(frame) = parsed.frame {
                        change.start_frame = Some(Some(frame));
                    } else if self.format == SubtitleFormat::MicroDvd
                        && let Some(m) = micro_dvd_field_time(ms, rate)
                    {
                        change.start_frame = Some(Some(m.frame));
                    }
                } else if let Some(frame) = parsed.frame {
                    change.start_frame = Some(Some(frame));
                }
            }
            TimeFieldRole::End => {
                if parsed.time_resolved {
                    let ms = field_precision_time(self.format, parsed.ms);
                    change.end = Some(DocumentTime::from_microseconds(ms * 1000));
                    if let Some(frame) = parsed.frame {
                        change.end_frame = Some(Some(frame));
                    } else if self.format == SubtitleFormat::MicroDvd
                        && let Some(m) = micro_dvd_field_time(ms, rate)
                    {
                        change.end_frame = Some(Some(m.frame));
                    }
                } else if let Some(frame) = parsed.frame {
                    change.end_frame = Some(Some(frame));
                }
            }
            TimeFieldRole::Duration => {
                self.stepped_time[TimeFieldRole::End as usize] = None;
                if parsed.time_resolved {
                    let new_end = field_precision_time(self.format, start_ms + parsed.ms.max(0));
                    change.end = Some(DocumentTime::from_microseconds(new_end * 1000));
                }
                if self.format == SubtitleFormat::MicroDvd {
                    let start_f = line.start_frame().unwrap_or(0);
                    if let Some(df) = parsed.frame {
                        change.end_frame = Some(Some(start_f + df.max(0)));
                    } else if parsed.time_resolved {
                        let new_end =
                            field_precision_time(self.format, start_ms + parsed.ms.max(0));
                        if let Some(m) = micro_dvd_field_time(new_end, rate) {
                            change.end_frame = Some(Some(m.frame));
                        }
                    }
                }
            }
        }
        let next_start = change.start.map_or(start_ms, |t| t.microseconds() / 1000);
        let next_end = change.end.map_or(end_ms, |t| t.microseconds() / 1000);
        self.attempted.clear();
        if self.has_end() && next_end < next_start {
            self.problem = EditorProblem::InvalidDraft(DraftProblem::EndBeforeStart);
        } else {
            self.problem = EditorProblem::None;
        }
        if !session.edit_draft(active, &change) {
            return false;
        }
        self.retime_typed_syllables(session, active);
        self.reload_from_session(session);
        true
    }

    /// Fits the last of the syllables typed before the line's times changed to its new end.
    fn retime_typed_syllables(&mut self, session: &mut DocumentSession, active: LineId) {
        let Some(typed) = self.syllables.as_ref().map(|it| it.text().to_owned()) else {
            return;
        };
        let committed = session.document().line(active).map(|line| &line.text);
        if self.active_record(session).map(|line| line.text).as_ref() != committed {
            let stored = self.stored_original(session, active, typed.into_bytes());
            session.edit_draft_text(active, stored);
        }
    }

    /// Stages a live-typed time value when live editing is enabled.
    pub fn time_typed(
        &mut self,
        session: &mut DocumentSession,
        role: TimeFieldRole,
        text: &str,
    ) -> bool {
        if !self.options.live_editing || !self.can_edit() || !self.has_line {
            return false;
        }
        self.stepped_time[role as usize] = None;
        let rate = session.document().parts().frame_rate;
        if typed_time(text, role, self.format, rate, self.active_timebase()).is_none() {
            return false;
        }
        if role == TimeFieldRole::Duration {
            self.stepped_time[TimeFieldRole::End as usize] = None;
            return self.has_end() && self.set_time(session, TimeFieldRole::Duration, text);
        }
        if !self.set_time(session, role, text) {
            return false;
        }
        let focused = if role == TimeFieldRole::Start { 0 } else { 1 };
        self.live_start_end(session, focused);
        true
    }

    fn live_start_end(&mut self, session: &mut DocumentSession, focused: usize) {
        for role in [TimeFieldRole::End, TimeFieldRole::Start] {
            if let Some(stepped) = self.stepped_time[role as usize].take() {
                let _ = self.set_time(session, role, &stepped);
            }
        }
        self.stepped_time[TimeFieldRole::Duration as usize] = None;
        if let Some(line) = self.active_record(session) {
            let start_ms = line.start.value.microseconds() / 1000;
            let end_ms = line.end.value.microseconds() / 1000;
            if self.has_end() && start_ms > end_ms {
                self.time_warnings[focused] = true;
                self.time_warned[focused] = true;
            } else if self.time_warned[0] {
                self.time_warnings[0] = false;
            } else if self.time_warned[1] {
                self.time_warnings[1] = false;
            }
        }
    }

    /// Records a mouse-wheel step on a time field, applying live if another start/end field has focus.
    pub fn time_stepped(
        &mut self,
        session: &mut DocumentSession,
        role: TimeFieldRole,
        text: String,
        focused: Option<TimeFieldRole>,
    ) {
        if !self.can_edit() || (role != TimeFieldRole::Start && !self.has_end()) {
            return;
        }
        self.stepped_time[role as usize] = Some(text);
        if self.options.live_editing {
            match focused {
                Some(TimeFieldRole::Start) => {
                    self.live_start_end(session, 0);
                }
                Some(TimeFieldRole::End) => {
                    self.live_start_end(session, 1);
                }
                Some(TimeFieldRole::Duration) => {
                    self.stepped_time[TimeFieldRole::End as usize] = None;
                }
                None => {}
            }
        }
    }

    /// Records a mouse-wheel step on a numeric field (`0=Layer, 1=MarginL, 2=MarginR, 3=MarginV`).
    pub fn number_stepped(&mut self, role: usize, text: String) {
        if !self.can_edit() || !self.ass_fields() || role >= 4 {
            return;
        }
        self.stepped_number[role] = Some(text);
    }

    /// Formats duration text for the currently focused duration field.
    pub fn edited_duration_text(&self, session: &DocumentSession) -> String {
        let Some(line) = self.active_record(session) else {
            return String::new();
        };
        edited_duration_text(&line, self.format, self.active_timebase())
    }

    fn style_for_active(&self) -> Option<&StyleValues> {
        self.styles.iter().find(|s| s.name == self.style)
    }

    fn display_to_raw_span(
        &self,
        role: EditorTextRole,
        start: usize,
        end: usize,
    ) -> (isize, isize) {
        if self.show_tags {
            (start as isize, end as isize)
        } else {
            let proj = project(&self.raw_text[role.index()]);
            (
                raw_offset(&proj, start, true) as isize,
                raw_offset(&proj, end, false) as isize,
            )
        }
    }

    /// The shown UTF-16 range of `bytes` in `role`'s text, while that text is still `against`.
    pub fn shown_range(
        &self,
        role: EditorTextRole,
        against: &[u8],
        bytes: &Range<usize>,
    ) -> Option<Range<usize>> {
        let stored = self.stored_text(role);
        if stored.as_bytes() != against {
            return None;
        }
        let shown = |end: usize| Some(self.shown_place(role, stored.get(..end)?));
        let (start, end) = (shown(bytes.start)?, shown(bytes.end)?);
        (start < end).then_some(start..end)
    }

    /// The shown UTF-16 offset of the place in `role`'s text that `before`, a start of [`Self::stored_text`], ends at.
    pub fn shown_place(&self, role: EditorTextRole, before: &str) -> usize {
        let stored = before.encode_utf16().count();
        let raw = match self.syllables_in(role) {
            Some(syllables) => syllables.from_karaoke(stored),
            None => stored,
        };
        self.raw_to_display_span(role, raw as isize, raw as isize).0
    }

    pub fn syllable_text(&self, role: EditorTextRole) -> Option<&SyllableText> {
        self.syllables_in(role)
    }

    fn raw_to_display_span(
        &self,
        role: EditorTextRole,
        start: isize,
        end: isize,
    ) -> (usize, usize) {
        let s = start.max(0) as usize;
        let e = end.max(0) as usize;
        if self.show_tags {
            (s, e)
        } else {
            let proj = project(&self.raw_text[role.index()]);
            (display_offset(&proj, s), display_offset(&proj, e))
        }
    }

    fn apply_raw_edit(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
        change: impl FnOnce(EditorText) -> EditorText,
    ) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some(active_line) = self.active_record(session) else {
            return false;
        };
        let carry = if role == EditorTextRole::Translation {
            self.carry_for_line(&active_line)
        } else {
            None
        };
        let (target_text, raw_start, raw_end) =
            if role == EditorTextRole::Translation && carry.is_some() {
                let inner = self.inner_translation(&active_line);
                let (s, e) = if self.show_tags {
                    (selection_start as isize, selection_end as isize)
                } else {
                    let proj = project(&inner);
                    (
                        raw_offset(&proj, selection_start, true) as isize,
                        raw_offset(&proj, selection_end, false) as isize,
                    )
                };
                (inner, s, e)
            } else {
                let (s, e) = self.display_to_raw_span(role, selection_start, selection_end);
                (self.raw_text[role.index()].clone(), s, e)
            };
        let state = EditorText::from_str(&target_text, raw_start, raw_end);
        let next = change(state);
        let next_utf8 = next.text_utf8();
        let bytes = if let Some(ref c) = carry {
            let mut out = Vec::with_capacity(c.leading.len() + next_utf8.len() + c.trailing.len());
            out.extend_from_slice(&c.leading);
            out.extend_from_slice(next_utf8.as_bytes());
            out.extend_from_slice(&c.trailing);
            out
        } else {
            next_utf8.as_bytes().to_vec()
        };
        let ok = match role {
            EditorTextRole::Original => self.edit_original(session, active, bytes),
            EditorTextRole::Translation => {
                let dc = DraftChange {
                    translation: Some(bytes),
                    ..Default::default()
                };
                session.edit_draft(active, &dc)
            }
        };
        if !ok {
            return false;
        }
        self.sync_active_line_fields(session);
        let (ds, de) = if role == EditorTextRole::Translation && carry.is_some() {
            let s = next.selection_start.max(0) as usize;
            let e = next.selection_end.max(0) as usize;
            if self.show_tags {
                (s, e)
            } else {
                let inner = self
                    .active_record(session)
                    .map(|l| self.inner_translation(&l))
                    .unwrap_or_default();
                let proj = project(&inner);
                (display_offset(&proj, s), display_offset(&proj, e))
            }
        } else {
            self.raw_to_display_span(role, next.selection_start, next.selection_end)
        };
        self.pending_selection = Some(SelectionRequest {
            role,
            start: ds,
            end: de,
        });
        self.cached_version = session.version();
        self.problem = EditorProblem::None;
        true
    }

    /// Toggles `b`, `i`, `u`, or `s` formatting at the given UTF-16 selection.
    pub fn toggle_tag_in(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        tag: char,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        let ass = self.ass_fields();
        let srt = self.format == SubtitleFormat::Srt;
        let mut style_val = self.style_for_active().is_some_and(|s| match tag {
            'b' => s.bold,
            'i' => s.italic,
            'u' => s.underline,
            's' => s.strike_out,
            _ => false,
        });
        if role == EditorTextRole::Translation
            && let Some(active_line) = self.active_record(session)
            && let Some(c) = self.carry_for_line(&active_line)
            && let Some(v) = c.tags.base.get(&vec![tag as u16])
        {
            style_val = v.as_slice() != [u16::from(b'0')];
        }
        self.apply_raw_edit(session, role, selection_start, selection_end, |state| {
            if ass {
                toggle_tag(state, tag as u16, style_val)
            } else {
                toggle_non_ass_tag(state, tag as u16, srt)
            }
        })
    }

    /// Applies a configured tag button (tag at caret, tag at start, or plain text insert).
    pub fn apply_tag_button_in(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        tag: &str,
        kind: TagButtonType,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        let style = self.style_for_active().cloned();
        let tag_u16 = to_utf16(tag);
        if session.edited_together().len() > 1 {
            if session.draft_line().is_some() && !session.commit_draft() {
                return false;
            }
            let selected = session.edited_together();
            let carries: std::collections::BTreeMap<LineId, (Vec<u8>, Vec<u8>)> = selected
                .iter()
                .filter_map(|&id| {
                    let shared = session.document().line(id)?;
                    let c = self.carry_for_line(shared)?;
                    Some((id, (c.leading, c.trailing)))
                })
                .collect();
            let show_tags = self.show_tags;
            let rev = session.revision();
            let res = session.run_on_unlocked(Command::new(
                b"Editing multiple lines".to_vec(),
                rev,
                selected.clone(),
                false,
                move |doc| {
                    let mut changed = false;
                    for id in selected {
                        let Some(shared) = doc.line(id) else {
                            continue;
                        };
                        let mut line = (**shared).clone();
                        let use_trans = !line.translation().is_empty();
                        let carry = if use_trans { carries.get(&id) } else { None };
                        let cur_utf8 = if let Some((lead, trail)) = carry {
                            let end = line.translation().len().saturating_sub(trail.len());
                            String::from_utf8_lossy(&line.translation()[lead.len()..end])
                                .into_owned()
                        } else {
                            String::from_utf8_lossy(if use_trans {
                                line.translation()
                            } else {
                                &line.text
                            })
                            .into_owned()
                        };
                        let (s, e) = if show_tags {
                            let len = to_utf16(&cur_utf8).len();
                            (
                                selection_start.min(len) as isize,
                                selection_end.min(len) as isize,
                            )
                        } else {
                            let proj = project(&cur_utf8);
                            let vis_len = to_utf16(&proj.text).len();
                            (
                                raw_offset(&proj, selection_start.min(vis_len), true) as isize,
                                raw_offset(&proj, selection_end.min(vis_len), false) as isize,
                            )
                        };
                        let state = EditorText::from_str(&cur_utf8, s, e);
                        let next = match kind {
                            TagButtonType::PlainText => insert_tag_button_text(state, &tag_u16),
                            TagButtonType::AtCaret | TagButtonType::AtStart => apply_tag_button(
                                state,
                                &tag_u16,
                                kind == TagButtonType::AtStart,
                                |name| {
                                    let s = style.as_ref()?;
                                    let val = style_tag_value(s, &to_utf8(name))?;
                                    Some(to_utf16(&val))
                                },
                            ),
                        };
                        let inner_bytes = next.text_utf8().into_bytes();
                        let next_bytes = if let Some((lead, trail)) = carry {
                            let mut out =
                                Vec::with_capacity(lead.len() + inner_bytes.len() + trail.len());
                            out.extend_from_slice(lead);
                            out.extend_from_slice(&inner_bytes);
                            out.extend_from_slice(trail);
                            out
                        } else {
                            inner_bytes
                        };
                        let current = if use_trans {
                            line.translation()
                        } else {
                            line.text.as_slice()
                        };
                        if next_bytes.as_slice() != current {
                            if use_trans {
                                line.set_translation(next_bytes);
                            } else {
                                line.text = next_bytes;
                            }
                            line.edited = true;
                            doc.replace_line(line.into());
                            changed = true;
                        }
                    }
                    changed
                },
            ));
            if res.is_ok() {
                self.reload_from_session(session);
                return true;
            }
            return false;
        }
        self.apply_raw_edit(
            session,
            role,
            selection_start,
            selection_end,
            |state| match kind {
                TagButtonType::PlainText => insert_tag_button_text(state, &tag_u16),
                TagButtonType::AtCaret | TagButtonType::AtStart => {
                    apply_tag_button(state, &tag_u16, kind == TagButtonType::AtStart, |name| {
                        let s = style.as_ref()?;
                        let val = style_tag_value(s, &to_utf8(name))?;
                        Some(to_utf16(&val))
                    })
                }
            },
        )
    }

    /// Replaces a misspelled UTF-16 display range and commits with the legacy spelling undo step name.
    pub fn replace_spelling_word(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        start_utf16: usize,
        end_utf16: usize,
        replacement: &str,
    ) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let (raw_start_s, raw_end_s) = self.display_to_raw_span(role, start_utf16, end_utf16);
        let mut raw = to_utf16(&self.raw_text[role.index()]);
        let s = (raw_start_s.max(0) as usize).min(raw.len());
        let e = (raw_end_s.max(0) as usize).clamp(s, raw.len());
        let repl_u16 = to_utf16(replacement);
        raw.splice(s..e, repl_u16.iter().copied());
        let next_utf8 = to_utf8(&raw);
        let bytes = next_utf8.into_bytes();
        let ok = match role {
            EditorTextRole::Original => self.edit_original(session, active, bytes),
            EditorTextRole::Translation => {
                let dc = DraftChange {
                    translation: Some(bytes),
                    ..Default::default()
                };
                session.edit_draft(active, &dc)
            }
        };
        if !ok {
            return false;
        }
        let committed = session.commit_draft_as(b"Correcting spelling errors in the text field");
        self.typing_step = None;
        self.last_typed = None;
        self.reload_from_session(session);
        let (ds, _) = self.raw_to_display_span(
            role,
            (s + repl_u16.len()) as isize,
            (s + repl_u16.len()) as isize,
        );
        self.pending_selection = Some(SelectionRequest {
            role,
            start: ds,
            end: ds,
        });
        committed
    }

    /// Inserts `\N` (or `\n` when `soft_line_break` is enabled) into the active draft, absorbing adjacent spaces.
    pub fn split_line(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        let Some(active) = session.selection().active else {
            return false;
        };
        let (raw_start_signed, raw_end_signed) =
            self.display_to_raw_span(role, selection_start, selection_end);
        let mut raw = to_utf16(&self.raw_text[role.index()]);
        let mut raw_start = (raw_start_signed.max(0) as usize).min(raw.len());
        let mut raw_end = (raw_end_signed.max(0) as usize).clamp(raw_start, raw.len());
        if raw_start > 0 && raw[raw_start - 1] == u16::from(b' ') {
            raw_start -= 1;
        }
        if raw_end < raw.len() && raw[raw_end] == u16::from(b' ') {
            raw_end += 1;
        }
        let brk = if self.options.soft_line_break {
            "\\n"
        } else {
            "\\N"
        };
        let brk_u16 = to_utf16(brk);
        raw.splice(raw_start..raw_end, brk_u16.iter().copied());
        let caret_raw = raw_start + brk_u16.len();
        let next_utf8 = to_utf8(&raw);
        let bytes = next_utf8.clone().into_bytes();
        let ok = match role {
            EditorTextRole::Original => self.edit_original(session, active, bytes),
            EditorTextRole::Translation => {
                let dc = DraftChange {
                    translation: Some(bytes),
                    ..Default::default()
                };
                session.edit_draft(active, &dc)
            }
        };
        if !ok {
            return false;
        }
        let idx = role.index();
        self.raw_text[idx] = next_utf8;
        let caret_display = if self.show_tags {
            self.shown_text[idx] = self.raw_text[idx].clone();
            caret_raw
        } else {
            let proj = project(&self.raw_text[idx]);
            let disp = display_offset(&proj, caret_raw);
            self.shown_text[idx] = proj.text;
            disp
        };
        self.pending_selection = Some(SelectionRequest {
            role,
            start: caret_display,
            end: caret_display,
        });
        self.update_syntax_runs(role);
        self.update_measures_for_times(self.active_start_ms, self.active_end_ms);
        self.cached_version = session.version();
        self.problem = EditorProblem::None;
        true
    }

    /// Inserts `\h` hard space at the selection.
    pub fn insert_hard_space(
        &mut self,
        session: &mut DocumentSession,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        let hs = to_utf16("\\h");
        self.apply_raw_edit(session, role, selection_start, selection_end, |state| {
            insert_tag_button_text(state, &hs)
        })
    }

    /// Sets `\an<1..=9>` alignment on the active line (in draft) or all selected lines (in one step).
    pub fn choose_alignment(&mut self, session: &mut DocumentSession, alignment: i32) -> bool {
        if !(1..=9).contains(&alignment) {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let tag = to_utf16(&format!("\\an{alignment}"));
        let pat = to_utf16("an([0-9]+)");
        if session.edited_together().len() > 1 {
            if session.draft_line().is_some() && !self.commit(session) {
                return false;
            }
            let selected = session.edited_together();
            let translation_mode = self.translation_mode;
            let move_tags = self.move_tags;
            let rev = session.revision();
            let res = session.run_on_unlocked(Command::new(
                b"Editing multiple lines".to_vec(),
                rev,
                selected.clone(),
                false,
                move |doc| {
                    let mut changed = false;
                    for &id in &selected {
                        let Some(orig) = doc.line(id) else {
                            continue;
                        };
                        let use_tr = translation_mode && !orig.translation().is_empty();
                        let mut next = (**orig).clone();
                        if use_tr {
                            let tr_src = String::from_utf8_lossy(orig.translation());
                            next.set_translation(
                                to_utf8(&crate::tag_commands::put_tag_in_line(
                                    to_utf16(&tr_src),
                                    &pat,
                                    &tag,
                                ))
                                .into_bytes(),
                            );
                            if move_tags {
                                let orig_src = String::from_utf8_lossy(&orig.text);
                                next.text = to_utf8(&crate::tag_commands::put_tag_in_line(
                                    to_utf16(&orig_src),
                                    &pat,
                                    &tag,
                                ))
                                .into_bytes();
                            }
                        } else {
                            let src = String::from_utf8_lossy(&orig.text);
                            next.text = to_utf8(&crate::tag_commands::put_tag_in_line(
                                to_utf16(&src),
                                &pat,
                                &tag,
                            ))
                            .into_bytes();
                        }
                        if doc.replace_line(next.into()) {
                            changed = true;
                        }
                    }
                    changed
                },
            ));
            let ok = res.is_ok();
            self.reload_from_session(session);
            return ok;
        }
        if self.translation_mode && self.move_tags && !self.raw_text[1].is_empty() {
            let orig_updated = to_utf8(&crate::tag_commands::put_tag_in_line(
                to_utf16(&self.raw_text[0]),
                &pat,
                &tag,
            ));
            let trans_updated = to_utf8(&crate::tag_commands::put_tag_in_line(
                to_utf16(&self.raw_text[1]),
                &pat,
                &tag,
            ));
            let dc = DraftChange {
                text: Some(self.stored_original(session, active, orig_updated.into_bytes())),
                translation: Some(trans_updated.into_bytes()),
                ..Default::default()
            };
            if !session.edit_draft(active, &dc) {
                return false;
            }
            self.reload_from_session(session);
            return true;
        }
        let role = if self.translation_mode && !self.raw_text[1].is_empty() {
            EditorTextRole::Translation
        } else {
            EditorTextRole::Original
        };
        let cur = to_utf16(&self.raw_text[role.index()]);
        let updated = to_utf8(&crate::tag_commands::put_tag_in_line(cur, &pat, &tag));
        let bytes = updated.into_bytes();
        let ok = match role {
            EditorTextRole::Original => self.edit_original(session, active, bytes),
            EditorTextRole::Translation => {
                let dc = DraftChange {
                    translation: Some(bytes),
                    ..Default::default()
                };
                session.edit_draft(active, &dc)
            }
        };
        if !ok {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Toggles the `unconfirmed` flag on all selected lines as one `"Mark unconfirmed"` undo step.
    pub fn toggle_unconfirmed(&mut self, session: &mut DocumentSession) -> bool {
        if !self.can_edit() || !self.has_line {
            return false;
        }
        if !self.translation_mode {
            self.problem = EditorProblem::UnconfirmedTranslationOnly;
            return false;
        }
        if session.draft_line().is_some() && !self.commit(session) {
            return false;
        }
        let selected = session.edited_together();
        if selected.is_empty() {
            return false;
        }
        let rev = session.revision();
        let res = session.run_on_unlocked(Command::new(
            b"Mark unconfirmed".to_vec(),
            rev,
            selected.clone(),
            false,
            move |doc| {
                let mut changed = false;
                for &id in &selected {
                    let Some(shared) = doc.line(id) else {
                        continue;
                    };
                    let mut line = (**shared).clone();
                    line.unconfirmed = !line.unconfirmed;
                    line.edited = true;
                    if doc.replace_line(line.into()) {
                        changed = true;
                    }
                }
                changed
            },
        ));
        match res {
            Ok(()) => {
                self.problem = EditorProblem::None;
                self.reload_from_session(session);
                true
            }
            Err(err) => {
                self.problem = refused(session, err);
                false
            }
        }
    }

    /// Toggles `unconfirmed` on the active line and advances to the next line (appending one at EOF).
    pub fn toggle_unconfirmed_and_advance(&mut self, session: &mut DocumentSession) -> bool {
        if !self.can_edit() || !self.has_line {
            return false;
        }
        if !self.translation_mode {
            self.problem = EditorProblem::UnconfirmedTranslationOnly;
            return false;
        }
        if !self.toggle_unconfirmed(session) {
            return false;
        }
        self.next_line(session, true)
    }

    /// Selects the next visible unconfirmed line in translation mode, wrapping around.
    pub fn find_next_unconfirmed(&mut self, session: &mut DocumentSession) -> bool {
        let mut cursor = self.next_unconfirmed;
        let ok = self.find_next_matching(
            session,
            &mut cursor,
            |line| line.unconfirmed,
            EditorProblem::NoUnconfirmedLines,
        );
        self.next_unconfirmed = cursor;
        ok
    }

    /// Selects the next visible untranslated line in translation mode, wrapping around.
    pub fn find_next_untranslated(&mut self, session: &mut DocumentSession) -> bool {
        let mut cursor = self.next_untranslated;
        let ok = self.find_next_matching(
            session,
            &mut cursor,
            |line| line.translation().is_empty(),
            EditorProblem::NoUntranslatedLines,
        );
        self.next_untranslated = cursor;
        ok
    }

    fn find_next_matching(
        &mut self,
        session: &mut DocumentSession,
        cursor: &mut usize,
        predicate: impl Fn(&Line) -> bool,
        not_found: EditorProblem,
    ) -> bool {
        if !self.translation_mode {
            self.problem = EditorProblem::SearchTranslationOnly;
            return false;
        }
        let matches: Vec<(usize, LineId)> = session
            .document()
            .lines()
            .enumerate()
            .filter(|(_, line)| line.visibility != LineVisibility::Hidden && predicate(line))
            .map(|(idx, line)| (idx, line.id))
            .collect();
        let chosen = matches
            .iter()
            .find(|(idx, _)| *idx >= *cursor)
            .or_else(|| matches.first())
            .copied();
        if let Some((idx, id)) = chosen {
            *cursor = idx + 1;
            self.show_line(session, id)
        } else {
            self.problem = not_found;
            false
        }
    }

    /// Extracts transferable tags from the active line's original text.
    pub fn original_tags(&self) -> Option<OriginalTags> {
        if !self.has_line {
            return None;
        }
        let orig = to_utf16(&self.raw_text[0]);
        let style = self.style_for_active();
        Some(read_original_tags(&orig, style, &self.styles))
    }

    /// Copies the original text into the translation field (in draft, preserving tag transfer runs when enabled).
    pub fn paste_all_to_translation(&mut self, session: &mut DocumentSession) -> bool {
        if !self.translation_mode || !self.can_edit() {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some(line) = self.active_record(session) else {
            return false;
        };
        let (next, extradata) = if let Some(c) = self.carry_for_line(&line) {
            let orig_u16 = to_utf16(&self.raw_text[0]);
            let draft = draft_of_original(&orig_u16, &c.tags);
            let composed = to_utf8(&compose_translation(&c.tags, &draft, None));
            let order = run_order(&draft.placements);
            let order_val = run_order_value(&c.tags, &composed, &order);
            self.saved_run_order_draft = order_val.as_ref().map(|_| order);
            (
                composed,
                Some(with_run_order_extradata(line.extra(), order_val)),
            )
        } else {
            (self.raw_text[0].clone(), None)
        };
        let dc = DraftChange {
            translation: Some(next.into_bytes()),
            extra: extradata,
            ..Default::default()
        };
        if !session.edit_draft(active, &dc) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Pastes the selected slice of displayed original text into the translation field at `translation_caret`.
    pub fn paste_selection_to_translation(
        &mut self,
        session: &mut DocumentSession,
        original_start: usize,
        original_end: usize,
        translation_caret: usize,
    ) -> bool {
        if !self.translation_mode || !self.can_edit() || original_start == original_end {
            return false;
        }
        let orig_u16 = to_utf16(&self.shown_text[0]);
        let from = original_start.min(original_end).min(orig_u16.len());
        let to = original_start.max(original_end).min(orig_u16.len());
        let piece = &orig_u16[from..to];
        let trans_u16 = to_utf16(&self.shown_text[1]);
        let caret = translation_caret.min(trans_u16.len());
        let mut next = Vec::with_capacity(trans_u16.len() + piece.len());
        next.extend_from_slice(&trans_u16[..caret]);
        next.extend_from_slice(piece);
        next.extend_from_slice(&trans_u16[caret..]);
        let next_caret = caret + piece.len();
        let next_str = to_utf8(&next);
        if !self.translation_edited(session, &next_str, next_caret) {
            return false;
        }
        self.pending_selection = Some(SelectionRequest {
            role: EditorTextRole::Translation,
            start: next_caret,
            end: next_caret,
        });
        true
    }

    /// Wraps the active line's original text in `{...}` comments in draft.
    pub fn comment_out_original(&mut self, session: &mut DocumentSession) -> bool {
        if !self.translation_mode || !self.can_edit() {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let wrapped = format!("{{{}}}", self.raw_text[0]);
        if !self.edit_original(session, active, wrapped.into_bytes()) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Places (or removes) transferable tag run `number` (or next unplaced when `0`) onto `[start, end)` in draft.
    pub fn place_run_in_translation(
        &mut self,
        session: &mut DocumentSession,
        mut number: i32,
        selection_start: usize,
        selection_end: usize,
    ) -> bool {
        if !self.can_edit() {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some(real) = self.active_record(session) else {
            return false;
        };
        let Some(c) = self.carry_for_line(&real) else {
            return false;
        };
        let inner_str = self.inner_translation(&real);
        let inner_u16 = to_utf16(&inner_str);
        let shown = project(&inner_str);
        let displayed = |at: usize| -> usize {
            if self.show_tags {
                display_offset(&shown, at.min(inner_u16.len()))
            } else {
                at.min(to_utf16(&shown.text).len())
            }
        };
        let from = displayed(selection_start.min(selection_end));
        let to = displayed(selection_start.max(selection_end));
        if from >= to {
            return false;
        }
        let mut draft = self.draft_for_line(&c.tags, &real);
        if number == 0 {
            number = next_unplaced_run(&c.tags, &draft.placements);
        }
        if number < 1 || number as usize > c.tags.runs.len() {
            return false;
        }
        let body_proj = project(&to_utf8(&draft.body));
        let start = raw_offset(&body_proj, from, true);
        let end = raw_offset(&body_proj, to, false);
        if start >= end || end > draft.body.len() {
            return false;
        }
        if draft.body[start..end].contains(&u16::from(b'{')) {
            return false;
        }
        if !place_run(&mut draft.placements, start, end, number) {
            return false;
        }
        if draft.placements.iter().any(|p| p.run == number)
            && !placement_holds(&c.tags, &draft, &[number])
        {
            return false;
        }
        let composed = to_utf8(&compose_translation(&c.tags, &draft, None));
        let order = run_order(&draft.placements);
        let order_val = run_order_value(&c.tags, &composed, &order);
        self.saved_run_order_draft = order_val.as_ref().map(|_| order);
        let extradata = with_run_order_extradata(real.extra(), order_val);
        let dc = DraftChange {
            translation: Some(composed.into_bytes()),
            extra: Some(extradata),
            ..Default::default()
        };
        if !session.edit_draft(active, &dc) {
            return false;
        }
        self.reload_from_session(session);
        let after_inner = self
            .active_record(session)
            .map(|l| self.inner_translation(&l))
            .unwrap_or_default();
        let after = project(&after_inner);
        self.pending_selection = Some(SelectionRequest {
            role: EditorTextRole::Translation,
            start: if self.show_tags {
                raw_offset(&after, from, true)
            } else {
                from
            },
            end: if self.show_tags {
                raw_offset(&after, to, false)
            } else {
                to
            },
        });
        true
    }

    /// Accepts all whole-word suggested tag placements on the translation draft (stays in draft).
    pub fn accept_suggested_runs(&mut self, session: &mut DocumentSession) -> bool {
        if !self.can_edit() {
            return false;
        }
        let Some(active) = session.selection().active else {
            return false;
        };
        let Some(real) = self.active_record(session) else {
            return false;
        };
        if real.translation().is_empty() {
            return false;
        }
        let Some(c) = self.carry_for_line(&real) else {
            return false;
        };
        let mut draft = self.draft_for_line(&c.tags, &real);
        let suggestions = self.suggested_runs_for(&c.tags, &real, &draft);
        if suggestions.is_empty() {
            return false;
        }
        for s in suggestions {
            place_run(&mut draft.placements, s.start, s.end, s.run);
        }
        keep_held_placements(&c.tags, &mut draft);
        let composed = to_utf8(&compose_translation(&c.tags, &draft, None));
        let order = run_order(&draft.placements);
        let order_val = run_order_value(&c.tags, &composed, &order);
        self.saved_run_order_draft = order_val.as_ref().map(|_| order);
        let extradata = with_run_order_extradata(real.extra(), order_val);
        let dc = DraftChange {
            translation: Some(composed.into_bytes()),
            extra: Some(extradata),
            ..Default::default()
        };
        if !session.edit_draft(active, &dc) {
            return false;
        }
        self.reload_from_session(session);
        true
    }

    /// Dismisses currently suggested runs for the active line without discarding the draft.
    pub fn dismiss_suggested_runs(&mut self, session: &DocumentSession) -> bool {
        let Some(real) = self.active_record(session) else {
            return false;
        };
        if real.translation().is_empty() {
            return false;
        }
        let Some(c) = self.carry_for_line(&real) else {
            return false;
        };
        let draft = self.draft_for_line(&c.tags, &real);
        let suggestions = self.suggested_runs_for(&c.tags, &real, &draft);
        if suggestions.is_empty() {
            return false;
        }
        let key = (real.id, real.text.clone(), real.style.to_vec());
        if self.dismissed_for.as_ref() != Some(&key) {
            self.dismissed_for = Some(key);
            self.dismissed_runs.clear();
        }
        for s in suggestions {
            self.dismissed_runs.insert(s.run);
        }
        true
    }

    /// Begins a live-preview font dialog session at the given selection.
    pub fn begin_font(
        &mut self,
        session: &DocumentSession,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
    ) -> Option<FontValues> {
        if !self.editable() {
            return None;
        }
        let ass = self.ass_fields();
        let carry = if role == EditorTextRole::Translation {
            self.active_record(session).and_then(|l| {
                self.carry_for_line(&l)
                    .map(|c| (self.inner_translation(&l), c))
            })
        } else {
            None
        };
        let (target_text, raw_start, raw_end, carry_leading, carry_trailing) =
            if let Some((inner, c)) = carry {
                let (s, e) = if self.show_tags {
                    (selection_start as isize, selection_end as isize)
                } else {
                    let proj = project(&inner);
                    (
                        raw_offset(&proj, selection_start, true) as isize,
                        raw_offset(&proj, selection_end, false) as isize,
                    )
                };
                (inner, s, e, c.leading, c.trailing)
            } else {
                let (s, e) = self.display_to_raw_span(role, selection_start, selection_end);
                (
                    self.raw_text[role.index()].clone(),
                    s,
                    e,
                    Vec::new(),
                    Vec::new(),
                )
            };
        let state = EditorText::from_str(&target_text, raw_start, raw_end);
        let base_font = if ass {
            self.style_for_active()
                .map(|s| FontValues {
                    name: to_utf16(&s.fontname),
                    size: to_utf16(&s.fontsize),
                    bold: s.bold,
                    italic: s.italic,
                    underline: s.underline,
                    strike_out: s.strike_out,
                })
                .unwrap_or_else(default_font_values)
        } else {
            default_font_values()
        };
        let (actual_font, position) = if ass {
            font_in_effect(&state, base_font)
        } else {
            (base_font, raw_start)
        };
        self.dialog = Some(DialogSession {
            role,
            several: session.edited_together().len() > 1,
            ass,
            format: self.non_ass_format(),
            opened: state.clone(),
            state,
            position,
            had_draft: session.draft_line().is_some(),
            history_cursor: session.history_cursor(),
            actual_font: actual_font.clone(),
            edited_font: actual_font.clone(),
            number: 1,
            actual_colour: TagColour::default(),
            edited_colour: TagColour::default(),
            carry_leading,
            carry_trailing,
        });
        Some(actual_font)
    }

    /// Applies an incremental font change during an open font dialog session.
    pub fn change_font(&mut self, session: &mut DocumentSession, chosen: &FontValues) -> bool {
        let Some(mut d) = self.dialog.take() else {
            return false;
        };
        let steps = font_steps(&d.edited_font, chosen, &d.actual_font, d.ass);
        if steps.is_empty() {
            self.dialog = Some(d);
            return false;
        }
        let ok = self.apply_dialog_change(
            session,
            &mut d,
            |state, pos, fmt| apply_steps(state, &steps, fmt, pos),
            |text, trans, fmt| apply_steps_to_line(text, trans, &steps, fmt),
        );
        if ok {
            d.edited_font = chosen.clone();
        }
        self.dialog = Some(d);
        ok
    }

    /// Begins a live-preview colour dialog session for colour slot `number` (`1..=4`).
    pub fn begin_colour(
        &mut self,
        session: &DocumentSession,
        number: i32,
        role: EditorTextRole,
        selection_start: usize,
        selection_end: usize,
    ) -> Option<TagColour> {
        if !self.editable() || !(1..=4).contains(&number) {
            return None;
        }
        let ass = self.ass_fields();
        let carry = if role == EditorTextRole::Translation {
            self.active_record(session).and_then(|l| {
                self.carry_for_line(&l)
                    .map(|c| (self.inner_translation(&l), c))
            })
        } else {
            None
        };
        let (target_text, raw_start, raw_end, carry_leading, carry_trailing) =
            if let Some((inner, c)) = carry {
                let (s, e) = if self.show_tags {
                    (selection_start as isize, selection_end as isize)
                } else {
                    let proj = project(&inner);
                    (
                        raw_offset(&proj, selection_start, true) as isize,
                        raw_offset(&proj, selection_end, false) as isize,
                    )
                };
                (inner, s, e, c.leading, c.trailing)
            } else {
                let (s, e) = self.display_to_raw_span(role, selection_start, selection_end);
                (
                    self.raw_text[role.index()].clone(),
                    s,
                    e,
                    Vec::new(),
                    Vec::new(),
                )
            };
        let state = EditorText::from_str(&target_text, raw_start, raw_end);
        let style_col = self
            .style_for_active()
            .map(|s| {
                let c = match number {
                    1 => s.primary,
                    2 => s.secondary,
                    3 => s.outline,
                    _ => s.back,
                };
                TagColour::rgba_ass(c.r as u8, c.g as u8, c.b as u8, c.a as u8)
            })
            .unwrap_or_else(|| TagColour::rgba_ass(255, 255, 255, 0));
        let (actual_colour, position) = if ass {
            colour_in_effect(&state, number, style_col)
        } else {
            (style_col, raw_start)
        };
        self.dialog = Some(DialogSession {
            role,
            several: session.edited_together().len() > 1,
            ass,
            format: self.non_ass_format(),
            opened: state.clone(),
            state,
            position,
            had_draft: session.draft_line().is_some(),
            history_cursor: session.history_cursor(),
            actual_font: FontValues::default(),
            edited_font: FontValues::default(),
            number,
            actual_colour,
            edited_colour: actual_colour,
            carry_leading,
            carry_trailing,
        });
        Some(actual_colour)
    }

    /// Applies an incremental colour change during an open colour dialog session.
    pub fn change_colour(&mut self, session: &mut DocumentSession, chosen: TagColour) -> bool {
        let Some(mut d) = self.dialog.take() else {
            return false;
        };
        let n = d.number;
        let actual = d.actual_colour;
        let ass = d.ass;
        let step = colour_non_ass_step(chosen);
        let ok = self.apply_dialog_change(
            session,
            &mut d,
            |state, pos, fmt| {
                if ass {
                    change_colour(state, n, actual, chosen)
                } else {
                    apply_steps(state, std::slice::from_ref(&step), fmt, pos)
                }
            },
            |text, trans, fmt| {
                if ass {
                    let target = if trans.is_empty() { text } else { trans };
                    let cur = std::mem::take(target);
                    *target = change_colour_in_line(cur, n, actual, chosen);
                } else {
                    apply_steps_to_line(text, trans, std::slice::from_ref(&step), fmt);
                }
            },
        );
        if ok {
            d.edited_colour = chosen;
        }
        self.dialog = Some(d);
        ok
    }

    fn apply_dialog_change(
        &mut self,
        session: &mut DocumentSession,
        d: &mut DialogSession,
        one: impl FnOnce(EditorText, isize, NonAssFormat) -> StepResult,
        several: impl Fn(&mut Vec<u16>, &mut Vec<u16>, NonAssFormat),
    ) -> bool {
        if d.several {
            if session.draft_line().is_some() && !session.commit_draft() {
                return false;
            }
            let selected = session.edited_together();
            let rev = session.revision();
            let fmt = d.format;
            let res = session.run_on_unlocked(Command::new(
                b"Editing multiple lines".to_vec(),
                rev,
                selected.clone(),
                false,
                move |doc| {
                    let mut changed = false;
                    for id in selected {
                        let Some(shared) = doc.line(id) else {
                            continue;
                        };
                        let mut line = (**shared).clone();
                        let mut text = to_utf16(&String::from_utf8_lossy(&line.text));
                        let mut trans = to_utf16(&String::from_utf8_lossy(line.translation()));
                        several(&mut text, &mut trans, fmt);
                        let next_text = to_utf8(&text).into_bytes();
                        let next_trans = to_utf8(&trans).into_bytes();
                        if next_text != line.text || next_trans != line.translation() {
                            line.text = next_text;
                            line.set_translation(next_trans);
                            line.edited = true;
                            doc.replace_line(line.into());
                            changed = true;
                        }
                    }
                    changed
                },
            ));
            if res.is_ok() {
                self.reload_from_session(session);
                return true;
            }
            return false;
        }

        let Some(active) = session.selection().active else {
            return false;
        };
        let res = one(d.state.clone(), d.position, d.format);
        d.state = res.state.clone();
        d.position = res.position;
        let inner_bytes = d.state.text_utf8().into_bytes();
        let bytes = if d.carry_leading.is_empty() && d.carry_trailing.is_empty() {
            inner_bytes
        } else {
            let mut out = Vec::with_capacity(
                d.carry_leading.len() + inner_bytes.len() + d.carry_trailing.len(),
            );
            out.extend_from_slice(&d.carry_leading);
            out.extend_from_slice(&inner_bytes);
            out.extend_from_slice(&d.carry_trailing);
            out
        };
        let ok = match d.role {
            EditorTextRole::Original => self.edit_original(session, active, bytes),
            EditorTextRole::Translation => {
                let dc = DraftChange {
                    translation: Some(bytes),
                    ..Default::default()
                };
                session.edit_draft(active, &dc)
            }
        };
        if ok {
            self.reload_from_session(session);
        }
        ok
    }

    /// Commits (`accepted == true`) or rolls back (`accepted == false`) an active font/colour dialog.
    pub fn end_dialog(&mut self, session: &mut DocumentSession, accepted: bool) {
        let Some(d) = self.dialog.take() else {
            return;
        };
        if accepted {
            if !d.several {
                let caret = caret_after_dialog(&d.state.text, d.position);
                let (ds, _) = self.raw_to_display_span(d.role, caret, caret);
                self.pending_selection = Some(SelectionRequest {
                    role: d.role,
                    start: ds,
                    end: ds,
                });
            }
        } else if d.several {
            session.go_to(d.history_cursor);
            self.reload_from_session(session);
        } else if d.had_draft {
            if let Some(active) = session.selection().active {
                let inner_bytes = d.opened.text_utf8().into_bytes();
                let bytes = if d.carry_leading.is_empty() && d.carry_trailing.is_empty() {
                    inner_bytes
                } else {
                    let mut out = Vec::with_capacity(
                        d.carry_leading.len() + inner_bytes.len() + d.carry_trailing.len(),
                    );
                    out.extend_from_slice(&d.carry_leading);
                    out.extend_from_slice(&inner_bytes);
                    out.extend_from_slice(&d.carry_trailing);
                    out
                };
                match d.role {
                    EditorTextRole::Original => {
                        self.edit_original(session, active, bytes);
                    }
                    EditorTextRole::Translation => {
                        let dc = DraftChange {
                            translation: Some(bytes),
                            ..Default::default()
                        };
                        session.edit_draft(active, &dc);
                    }
                }
            }
            self.reload_from_session(session);
        } else {
            self.discard(session);
        }
    }
}
