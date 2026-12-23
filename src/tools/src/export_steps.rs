use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_editor_core::tag_cleanup::{
    BlockScope, CleanupOptions, TAG_FAMILY_COUNT, TagCleanupOptions, TagFamilies, TagFamily, apply,
};
use hikari_subtitle::{DocumentTime, Line, SharedLine, decode_styles};

use crate::aegisub_frame_times::AegisubFrameTimes;
use crate::tag_removal::{TagRemovalLines, remove_tags_with};
use crate::timecodes_file::{TIMECODES_DENOMINATOR, Timecodes, TimecodesFormat};

pub const KARAOKE_TEMPLATE_STEP: &str = "karaoke-template";
pub const REMOVE_TAGS_STEP: &str = "remove-tags";
pub const TRANSFORM_FRAME_RATE_STEP: &str = "transform-frame-rate";
pub const FIX_STYLES_STEP: &str = "fix-styles";
pub const EXPORT_FILTERS_KEY: &[u8] = b"Export Filters";

const LUA_PREFIX: &str = "lua:";
const KARAOKE_TEMPLATE_FILTER: &str = "Karaoke template";

/// Value held for one setting key in an [`ExportStep`].
#[derive(Clone, Debug, PartialEq)]
pub enum ExportStepValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

pub type ExportStepSettings = BTreeMap<String, ExportStepValue>;

/// One before-export filter step in an [`ExportRecipe`].
#[derive(Clone, Debug, PartialEq)]
pub struct ExportStep {
    pub id: String,
    pub on: bool,
    pub settings: ExportStepSettings,
}

/// Ordered list of before-export steps and their settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportRecipe {
    pub steps: Vec<ExportStep>,
}

/// Descriptor of an export filter provided by a loaded script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptFilterInfo {
    pub name: String,
    pub description: String,
    pub priority: i32,
    pub has_config: bool,
}

/// Readiness state of an automation script supplying export filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptReadyState {
    Ready,
    Running,
    Other,
}

/// Minimal script metadata needed to list available before-export steps without coupling to B10.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportScriptInfo {
    pub path: String,
    pub state: ScriptReadyState,
    pub filters: Vec<ScriptFilterInfo>,
}

/// A before-export step Export As can offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvailableStep {
    pub id: String,
    pub name: String,
    pub aegisub_name: String,
    pub priority: i32,
    pub script: String,
    pub has_config: bool,
}

/// Result produced by an external Lua/karaoke export filter.
#[derive(Clone)]
pub struct ExportFilterOutput {
    pub document: SubtitleDocument,
    pub lines_changed: usize,
    pub warnings: Vec<String>,
}

/// Failure reported by an [`ExportFilterRunner`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportFilterError {
    Busy,
    Cancelled,
    NotApplied,
    ScriptError(String),
}

impl fmt::Display for ExportFilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("export filter runner is busy"),
            Self::Cancelled => f.write_str("export filter cancelled"),
            Self::NotApplied => f.write_str("export filter result could not be applied"),
            Self::ScriptError(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ExportFilterError {}

/// External Lua/karaoke export-filter runner implemented by L4/B10 and injected into [`run_export_steps`].
pub trait ExportFilterRunner: Send + Sync + 'static {
    /// Whether `script_file` is loaded, trusted, and provides `filter_name`.
    fn is_available(&self, script_file: &str, filter_name: &str) -> bool;

    /// Runs `filter_name` from `script_file` against `document`.
    ///
    /// May block on IPC to `hikari-lua-helper`; must be called off the UI thread.
    fn run_filter(
        &self,
        script_file: &str,
        filter_name: &str,
        document: &SubtitleDocument,
        settings: &ExportStepSettings,
        cancel: &AtomicBool,
    ) -> Result<ExportFilterOutput, ExportFilterError>;
}

/// Final state of a single step in [`ExportStepsResult`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportStepState {
    Done,
    Failed,
    NotRun,
    Skipped,
    Stopped,
}

/// Structured failure cause for a failed [`ExportStepOutcome`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExportStepProblem {
    #[default]
    None,
    ScriptError,
    NotApplied,
    NoTimecodes,
    BadFrameRate,
    Busy,
}

/// Per-step report returned by [`run_export_steps`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportStepOutcome {
    pub id: String,
    pub name: String,
    pub state: ExportStepState,
    pub lines: usize,
    pub problem: ExportStepProblem,
    pub error: String,
    pub warnings: Vec<String>,
}

/// Input and output frame tables for [`transform_frame_rate`].
pub struct FrameRateChange {
    pub input: AegisubFrameTimes,
    pub output: AegisubFrameTimes,
}

/// Progress callback invoked before each enabled export step runs.
pub type StepStartedCallback<'a> = &'a mut dyn FnMut(usize, usize, &str);

/// Context supplied to [`run_export_steps`].
#[derive(Default)]
pub struct ExportStepsContext<'a> {
    pub timecodes: Option<AegisubFrameTimes>,
    pub filters: Option<&'a dyn ExportFilterRunner>,
    pub started: Option<StepStartedCallback<'a>>,
}

/// Outcome of running every enabled step in an [`ExportRecipe`].
pub struct ExportStepsResult {
    pub document: SubtitleDocument,
    pub steps: Vec<ExportStepOutcome>,
    pub failed: bool,
    pub stopped: bool,
}

/// Encodes a Lua export filter id as `lua:<script_file>/<filter_name>`.
pub fn lua_step_id(script_file: &str, filter_name: &str) -> String {
    format!("{LUA_PREFIX}{script_file}/{filter_name}")
}

/// Splits a `lua:` step id into `(script_file, filter_name)`.
pub fn lua_step_parts(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix(LUA_PREFIX)?;
    rest.split_once('/')
}

fn built_in_steps() -> Vec<AvailableStep> {
    vec![
        AvailableStep {
            id: KARAOKE_TEMPLATE_STEP.to_owned(),
            name: "Apply karaoke template".to_owned(),
            aegisub_name: KARAOKE_TEMPLATE_FILTER.to_owned(),
            priority: 2000,
            script: String::new(),
            has_config: false,
        },
        AvailableStep {
            id: TRANSFORM_FRAME_RATE_STEP.to_owned(),
            name: "Transform frame rate".to_owned(),
            aegisub_name: "Transform Framerate".to_owned(),
            priority: 1000,
            script: String::new(),
            has_config: true,
        },
        AvailableStep {
            id: REMOVE_TAGS_STEP.to_owned(),
            name: "Remove tags".to_owned(),
            aegisub_name: "Clean Tags".to_owned(),
            priority: 0,
            script: String::new(),
            has_config: true,
        },
        AvailableStep {
            id: FIX_STYLES_STEP.to_owned(),
            name: "Set unknown styles to Default".to_owned(),
            aegisub_name: "Fix Styles".to_owned(),
            priority: -5000,
            script: String::new(),
            has_config: false,
        },
    ]
}

fn script_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
        .to_owned()
}

/// Lists the four built-in steps plus filters from ready/running scripts in Aegisub priority order.
pub fn available_steps(scripts: &[ExportScriptInfo]) -> Vec<AvailableStep> {
    let mut steps = built_in_steps();
    let built_in_count = steps.len();
    let mut ids = BTreeSet::new();
    for script in scripts {
        if !matches!(
            script.state,
            ScriptReadyState::Ready | ScriptReadyState::Running
        ) {
            continue;
        }
        let file = script_file_name(&script.path);
        for filter in &script.filters {
            if let Some(built_in) = steps[..built_in_count]
                .iter_mut()
                .find(|step| step.aegisub_name == filter.name)
            {
                if built_in.id == KARAOKE_TEMPLATE_STEP && built_in.script.is_empty() {
                    built_in.script = file.clone();
                }
                continue;
            }
            let id = lua_step_id(&file, &filter.name);
            if !ids.insert(id.clone()) {
                continue;
            }
            steps.push(AvailableStep {
                id,
                name: filter.name.clone(),
                aegisub_name: filter.name.clone(),
                priority: filter.priority,
                script: file.clone(),
                has_config: filter.has_config,
            });
        }
    }
    steps.sort_by_key(|step| std::cmp::Reverse(step.priority));
    steps
}

/// Finds an [`AvailableStep`] by id.
pub fn find_step<'a>(available: &'a [AvailableStep], id: &str) -> Option<&'a AvailableStep> {
    available.iter().find(|step| step.id == id)
}

/// Default settings map for a built-in step id.
pub fn default_settings(id: &str) -> ExportStepSettings {
    match id {
        REMOVE_TAGS_STEP => BTreeMap::from([
            ("cleanTags".to_owned(), ExportStepValue::Bool(true)),
            ("scope".to_owned(), ExportStepValue::Text("all".to_owned())),
        ]),
        TRANSFORM_FRAME_RATE_STEP => BTreeMap::from([
            ("input".to_owned(), ExportStepValue::Float(23.976)),
            (
                "output".to_owned(),
                ExportStepValue::Text("variable".to_owned()),
            ),
            ("outputFps".to_owned(), ExportStepValue::Float(23.976)),
            ("reverse".to_owned(), ExportStepValue::Bool(false)),
        ]),
        _ => BTreeMap::new(),
    }
}

/// Builds a recipe listing every available step turned off with its default settings.
pub fn new_step_list(available: &[AvailableStep]) -> ExportRecipe {
    ExportRecipe {
        steps: available
            .iter()
            .map(|step| ExportStep {
                id: step.id.clone(),
                on: false,
                settings: default_settings(&step.id),
            })
            .collect(),
    }
}

/// Splits a `|`-separated `Export Filters` value into non-empty filter names.
pub fn export_filter_names_from_line(line: &str) -> Vec<String> {
    line.split('|')
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Reads `[Aegisub Project Garbage]` `Export Filters` names from `document`.
pub fn export_filter_names(document: &SubtitleDocument) -> Vec<String> {
    document
        .project_garbage(EXPORT_FILTERS_KEY)
        .as_deref()
        .map(|bytes| export_filter_names_from_line(&String::from_utf8_lossy(bytes)))
        .unwrap_or_default()
}

/// Builds an enabled [`ExportRecipe`] from Aegisub `Export Filters` names.
pub fn recipe_from_export_filters(names: &[String], available: &[AvailableStep]) -> ExportRecipe {
    let mut steps = Vec::new();
    let mut seen = BTreeSet::new();
    for name in names {
        let id = available
            .iter()
            .find(|step| step.aegisub_name == *name)
            .map(|step| step.id.clone())
            .unwrap_or_else(|| lua_step_id("", name));
        if seen.insert(id.clone()) {
            let settings = default_settings(&id);
            steps.push(ExportStep {
                id,
                on: true,
                settings,
            });
        }
    }
    ExportRecipe { steps }
}

/// Serializes the enabled steps of `recipe` as a `|`-separated Aegisub `Export Filters` line.
pub fn export_filters_line(recipe: &ExportRecipe, available: &[AvailableStep]) -> String {
    let mut line = String::new();
    for step in &recipe.steps {
        if !step.on {
            continue;
        }
        let name = find_step(available, &step.id)
            .map(|found| found.aegisub_name.as_str())
            .or_else(|| lua_step_parts(&step.id).map(|(_, filter)| filter))
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        if !line.is_empty() {
            line.push('|');
        }
        line.push_str(name);
    }
    line
}

fn ascii_lower(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(u8::to_ascii_lowercase).collect()
}

/// Sets every line whose style does not exist in `document` (ASCII case-insensitive) to `Default`.
pub fn fix_unknown_styles(document: &mut SubtitleDocument) -> usize {
    let styles: BTreeSet<Vec<u8>> = decode_styles(document)
        .into_iter()
        .map(|s| ascii_lower(&s.name))
        .collect();
    let mut changed = 0usize;
    document.update_lines(|line| {
        if line.unparsed || styles.contains(&ascii_lower(&line.style)) {
            return None;
        }
        let mut next = (**line).clone();
        next.style = b"Default".to_vec();
        next.edited = true;
        changed += 1;
        Some(SharedLine::new(next))
    });
    changed
}

/// Builds a constant-frame-rate [`AegisubFrameTimes`] matching Aegisub's `agi::vfr::Framerate(double)`.
pub fn constant_frame_times(fps: f64) -> Option<AegisubFrameTimes> {
    if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
        return None;
    }
    Some(AegisubFrameTimes::from_timecodes(&Timecodes {
        format: TimecodesFormat::V2,
        starts_ms: vec![0],
        numerator: (fps * TIMECODES_DENOMINATOR as f64) as i64,
        last: 0,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParamClass {
    Other,
    Start,
    End,
    Karaoke,
}

struct FrameRateTransform<'a> {
    input: &'a AegisubFrameTimes,
    output: &'a AegisubFrameTimes,
    old_start: i64,
    old_end: i64,
    new_start: i64,
    new_end: i64,
    old_k: i64,
    new_k: i64,
}

impl<'a> FrameRateTransform<'a> {
    fn new(change: &'a FrameRateChange) -> Self {
        Self {
            input: &change.input,
            output: &change.output,
            old_start: 0,
            old_end: 0,
            new_start: 0,
            new_end: 0,
            old_k: 0,
            new_k: 0,
        }
    }

    fn trunc_cs(ms: i64) -> i64 {
        ms / 10 * 10
    }

    fn convert(&self, ms: i64) -> i64 {
        let frame = self.output.frame_at(ms);
        let frame_start = self.output.start_of(frame);
        let frame_dur = self.output.start_of(frame + 1) - frame_start;
        let dist = (ms - frame_start) as f64 / frame_dur as f64;
        let new_start = self.input.start_of(frame);
        let new_dur = self.input.start_of(frame + 1) - new_start;
        (new_start as f64 + new_dur as f64 * dist) as i64
    }

    fn value(&mut self, kind: ParamClass, param: i64) -> i64 {
        match kind {
            ParamClass::Start => {
                let v = self.convert(Self::trunc_cs(self.old_start) + param) - self.new_start;
                if v == 0 && param != 0 { 1 } else { v }
            }
            ParamClass::End => self.new_end - self.convert(Self::trunc_cs(self.old_end) - param),
            ParamClass::Karaoke => {
                let start = self.old_start / 10 + self.old_k + param;
                let v = (self.convert(start * 10) - self.new_start) / 10 - self.new_k;
                self.old_k += param;
                self.new_k += v;
                v
            }
            ParamClass::Other => param,
        }
    }

    fn atoi_of(bytes: &[u8]) -> i64 {
        let mut i = 0;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let neg = if bytes.get(i) == Some(&b'-') {
            i += 1;
            true
        } else {
            if bytes.get(i) == Some(&b'+') {
                i += 1;
            }
            false
        };
        let mut acc = 0i64;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            acc = acc
                .saturating_mul(10)
                .saturating_add((bytes[i] - b'0') as i64);
            i += 1;
        }
        if neg { -acc } else { acc }
    }

    fn params(args: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut from = 0usize;
        let mut push = |start: usize, to: usize| {
            let mut a = start;
            let mut b = to;
            while a < b && matches!(args[a], b' ' | b'\t') {
                a += 1;
            }
            while b > a && matches!(args[b - 1], b' ' | b'\t') {
                b -= 1;
            }
            out.push((a, b - a));
        };
        for (i, &c) in args.iter().enumerate() {
            if c == b'(' {
                depth += 1;
            } else if c == b')' {
                depth -= 1;
            } else if c == b',' && depth == 0 {
                push(from, i);
                from = i + 1;
            }
        }
        push(from, args.len());
        out
    }

    fn classes(tag: &[u8], count: usize) -> &'static [ParamClass] {
        use ParamClass::*;
        match tag {
            b"move" if count >= 6 => &[Other, Other, Other, Other, Start, Start],
            b"fad" => &[Start, End],
            b"fade" => &[Other, Other, Other, Start, Start, Start, Start],
            b"t" if count == 3 || count == 4 => &[Start, Start],
            _ => &[],
        }
    }

    fn transform_tag(&mut self, tag: &[u8]) -> Vec<u8> {
        let name = &tag[1..];
        for karaoke in [&b"kf"[..], b"ko", b"k", b"K"] {
            if let Some(rest) = name.strip_prefix(karaoke) {
                if karaoke == b"k"
                    && let Some(&first) = rest.first()
                    && !(first.is_ascii_digit() || first == b'-' || first == b' ')
                {
                    break;
                }
                let mut out = vec![b'\\'];
                out.extend_from_slice(karaoke);
                let v = self.value(ParamClass::Karaoke, Self::atoi_of(rest));
                out.extend_from_slice(v.to_string().as_bytes());
                return out;
            }
        }
        for timed in [&b"move"[..], b"fade", b"fad", b"t"] {
            if let Some(after) = name.strip_prefix(timed)
                && after.starts_with(b"(")
            {
                let open = timed.len() + 1;
                let mut close = name.len();
                let mut depth = 0i32;
                for (k, &c) in name.iter().enumerate().skip(open) {
                    if c == b'(' {
                        depth += 1;
                    } else if c == b')' {
                        if depth == 0 {
                            close = k;
                            break;
                        }
                        depth -= 1;
                    }
                }
                let args = &name[open..close];
                let spans = Self::params(args);
                let kinds = Self::classes(timed, spans.len());
                let mut out = Vec::new();
                let mut copied = 0usize;
                for (k, &kind) in kinds.iter().enumerate() {
                    if k >= spans.len() {
                        break;
                    }
                    let (start, len) = spans[k];
                    if kind == ParamClass::Other || len == 0 {
                        continue;
                    }
                    out.extend_from_slice(&args[copied..start]);
                    let v = self.value(kind, Self::atoi_of(&args[start..start + len]));
                    out.extend_from_slice(v.to_string().as_bytes());
                    copied = start + len;
                }
                out.extend_from_slice(&args[copied..]);
                let mut result = vec![b'\\'];
                result.extend_from_slice(timed);
                result.push(b'(');
                result.extend_from_slice(&out);
                result.extend_from_slice(&name[close..]);
                return result;
            }
        }
        tag.to_vec()
    }

    fn transform_block(&mut self, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len());
        let mut i = 0usize;
        while i < body.len() {
            if body[i] != b'\\' {
                out.push(body[i]);
                i += 1;
                continue;
            }
            let transform = body[i + 1..].starts_with(b"t(");
            let mut end = i + 1;
            let mut depth = 0i32;
            while end < body.len() && (depth > 0 || body[end] != b'\\') {
                if transform {
                    if body[end] == b'(' {
                        depth += 1;
                    } else if body[end] == b')' {
                        depth -= 1;
                    }
                }
                end += 1;
            }
            out.extend_from_slice(&self.transform_tag(&body[i..end]));
            i = end;
        }
        out
    }

    fn transform_blocks(&mut self, line: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(line.len());
        let mut i = 0usize;
        while i < line.len() {
            let Some(rel) = line[i..].iter().position(|&b| b == b'{') else {
                out.extend_from_slice(&line[i..]);
                break;
            };
            let open = i + rel;
            out.extend_from_slice(&line[i..=open]);
            let end = line[open + 1..]
                .iter()
                .position(|&b| b == b'}')
                .map_or(line.len(), |r| open + 1 + r);
            out.extend_from_slice(&self.transform_block(&line[open + 1..end]));
            i = end;
        }
        out
    }

    fn transform_line(&mut self, line: &mut Line) {
        self.old_start = line.start.value.microseconds() / 1000;
        self.old_end = line.end.value.microseconds() / 1000;
        self.old_k = 0;
        self.new_k = 0;
        self.new_start = Self::trunc_cs(self.convert(self.old_start));
        self.new_end = Self::trunc_cs(self.convert(self.old_end) + 9);
        line.text = self.transform_blocks(&line.text);
        line.start.value = DocumentTime::from_microseconds(self.new_start * 1000);
        line.end.value = DocumentTime::from_microseconds(self.new_end * 1000);
    }
}

/// Applies Aegisub's Transform Framerate to every line's timestamps and timed override tags.
pub fn transform_frame_rate(document: &mut SubtitleDocument, change: &FrameRateChange) -> usize {
    let mut transform = FrameRateTransform::new(change);
    let mut changed = 0usize;
    document.update_lines(|line| {
        if line.unparsed {
            return None;
        }
        let mut next = (**line).clone();
        transform.transform_line(&mut next);
        if next.start.value == line.start.value
            && next.end.value == line.end.value
            && next.text == line.text
        {
            return None;
        }
        next.edited = true;
        changed += 1;
        Some(SharedLine::new(next))
    });
    changed
}

fn setting_bool(settings: &ExportStepSettings, name: &str) -> Option<bool> {
    match settings.get(name) {
        Some(ExportStepValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn setting_float(settings: &ExportStepSettings, name: &str) -> Option<f64> {
    match settings.get(name) {
        Some(ExportStepValue::Float(v)) => Some(*v),
        Some(ExportStepValue::Int(v)) => Some(*v as f64),
        _ => None,
    }
}

fn setting_text<'a>(settings: &'a ExportStepSettings, name: &str) -> Option<&'a str> {
    match settings.get(name) {
        Some(ExportStepValue::Text(v)) => Some(v.as_str()),
        _ => None,
    }
}

const TAG_FAMILIES: [TagFamily; TAG_FAMILY_COUNT] = [
    TagFamily::Colour,
    TagFamily::Alpha,
    TagFamily::Border,
    TagFamily::Shadow,
    TagFamily::Blur,
    TagFamily::Font,
    TagFamily::Scale,
    TagFamily::Spacing,
    TagFamily::Rotation,
    TagFamily::Shear,
    TagFamily::FontStyle,
    TagFamily::Position,
    TagFamily::Origin,
    TagFamily::Alignment,
    TagFamily::Clip,
    TagFamily::Fade,
    TagFamily::Transform,
    TagFamily::Karaoke,
    TagFamily::Reset,
    TagFamily::WrapStyle,
    TagFamily::Drawing,
    TagFamily::Other,
];

fn remove_tags_settings(settings: &ExportStepSettings) -> TagCleanupOptions {
    let families = setting_text(settings, "families").unwrap_or_default();
    let families = (families.split(',')).filter_map(|index| {
        TAG_FAMILIES
            .get(index.trim().parse::<usize>().ok()?)
            .copied()
    });
    let scope = match setting_text(settings, "scope").unwrap_or("all") {
        "start" => BlockScope::Start,
        "inline" => BlockScope::Inline,
        _ => BlockScope::All,
    };
    let on = |name: &str| setting_bool(settings, name).unwrap_or(false);
    TagCleanupOptions {
        families: TagFamilies::from_iter_families(families),
        scope,
        cleanup: CleanupOptions {
            remove_comments: on("removeComments"),
            merge_blocks: on("mergeBlocks"),
            drop_redundant: on("dropRedundant"),
            clean_tags: on("cleanTags"),
            delete_empty_lines: on("deleteEmptyLines"),
        },
    }
}

fn step_name(available: &[AvailableStep], id: &str) -> String {
    if let Some(step) = find_step(available, id) {
        return step.name.clone();
    }
    lua_step_parts(id)
        .map(|(_, filter)| filter.to_owned())
        .unwrap_or_else(|| id.to_owned())
}

/// Runs the enabled steps of `recipe` in order on `document`, stopping early on failure or `cancel`.
pub fn run_export_steps(
    mut document: SubtitleDocument,
    recipe: &ExportRecipe,
    available: &[AvailableStep],
    mut context: ExportStepsContext<'_>,
    cancel: &AtomicBool,
) -> ExportStepsResult {
    let enabled: Vec<&ExportStep> = recipe.steps.iter().filter(|s| s.on).collect();
    let total = enabled.len();
    let mut outcomes = Vec::with_capacity(total);
    let mut failed = false;

    for (idx, step) in enabled.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let name = step_name(available, &step.id);
        if let Some(started) = context.started.as_deref_mut() {
            started(idx, total, &name);
        }
        let mut outcome = ExportStepOutcome {
            id: step.id.clone(),
            name,
            state: ExportStepState::Done,
            lines: 0,
            problem: ExportStepProblem::None,
            error: String::new(),
            warnings: Vec::new(),
        };
        match step.id.as_str() {
            FIX_STYLES_STEP => {
                outcome.lines = fix_unknown_styles(&mut document);
            }
            TRANSFORM_FRAME_RATE_STEP => {
                let constant =
                    setting_text(&step.settings, "output").unwrap_or("variable") == "constant";
                let mut input =
                    constant_frame_times(setting_float(&step.settings, "input").unwrap_or(0.0));
                let mut output = if constant {
                    constant_frame_times(setting_float(&step.settings, "outputFps").unwrap_or(0.0))
                } else {
                    context.timecodes.clone()
                };
                match (input.take(), output.take()) {
                    (Some(mut inp), Some(mut outp)) => {
                        if setting_bool(&step.settings, "reverse").unwrap_or(false) {
                            std::mem::swap(&mut inp, &mut outp);
                        }
                        outcome.lines = transform_frame_rate(
                            &mut document,
                            &FrameRateChange {
                                input: inp,
                                output: outp,
                            },
                        );
                    }
                    (inp, _) => {
                        outcome.state = ExportStepState::Failed;
                        outcome.problem = if inp.is_none() || constant {
                            ExportStepProblem::BadFrameRate
                        } else {
                            ExportStepProblem::NoTimecodes
                        };
                    }
                }
            }
            REMOVE_TAGS_STEP => {
                let options = remove_tags_settings(&step.settings);
                let mut session = DocumentSession::new(document.clone(), false);
                let removed = remove_tags_with(
                    &mut session,
                    TagRemovalLines::File,
                    options.cleanup.delete_empty_lines,
                    None,
                    |text| apply(&String::from_utf8_lossy(text), options).into_bytes(),
                );
                if let Ok(changed) = removed {
                    outcome.lines = changed;
                    document = session.document().clone();
                }
            }
            _ => {
                let (script, filter) = if step.id == KARAOKE_TEMPLATE_STEP {
                    (
                        find_step(available, &step.id)
                            .map(|s| s.script.as_str())
                            .unwrap_or(""),
                        KARAOKE_TEMPLATE_FILTER,
                    )
                } else if let Some((s, f)) = lua_step_parts(&step.id) {
                    (s, f)
                } else {
                    ("", "")
                };
                let runner = context
                    .filters
                    .filter(|r| !script.is_empty() && r.is_available(script, filter));
                if let Some(runner) = runner {
                    match runner.run_filter(script, filter, &document, &step.settings, cancel) {
                        Ok(out) => {
                            document = out.document;
                            outcome.lines = out.lines_changed;
                            outcome.warnings = out.warnings;
                        }
                        Err(ExportFilterError::Cancelled) => {
                            outcome.state = ExportStepState::Stopped;
                        }
                        Err(ExportFilterError::Busy) => {
                            outcome.state = ExportStepState::Failed;
                            outcome.problem = ExportStepProblem::Busy;
                        }
                        Err(ExportFilterError::NotApplied) => {
                            outcome.state = ExportStepState::Failed;
                            outcome.problem = ExportStepProblem::NotApplied;
                        }
                        Err(ExportFilterError::ScriptError(msg)) => {
                            if cancel.load(Ordering::Acquire) {
                                outcome.state = ExportStepState::Stopped;
                            } else {
                                outcome.state = ExportStepState::Failed;
                                outcome.problem = ExportStepProblem::ScriptError;
                                outcome.error = msg;
                            }
                        }
                    }
                } else {
                    outcome.state = ExportStepState::Skipped;
                }
            }
        }
        let step_failed = outcome.state == ExportStepState::Failed;
        let step_stopped = outcome.state == ExportStepState::Stopped;
        outcomes.push(outcome);
        if step_failed {
            failed = true;
            break;
        }
        if step_stopped {
            break;
        }
    }

    let stopped = !failed
        && (cancel.load(Ordering::Acquire)
            || outcomes.iter().any(|o| o.state == ExportStepState::Stopped));
    for step in enabled.iter().skip(outcomes.len()) {
        outcomes.push(ExportStepOutcome {
            id: step.id.clone(),
            name: step_name(available, &step.id),
            state: ExportStepState::NotRun,
            lines: 0,
            problem: ExportStepProblem::None,
            error: String::new(),
            warnings: Vec::new(),
        });
    }

    ExportStepsResult {
        document,
        steps: outcomes,
        failed,
        stopped,
    }
}
