use std::fmt;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use hikari_shape::Point;
use hikari_subtitle::SubtitleFormat;

pub const SERVICE_SLOTS: [&str; 11] = [
    "spell_checker",
    "subtitle_renderer",
    "shape_clipper",
    "regex_engine",
    "morph_analyzer",
    "font_resolver",
    "text_measure",
    "audio_peaks",
    "glyph_outlines",
    "lua_node_executor",
    "credential_store",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceError {
    Failed(String),
    Unsupported(String),
    Denied(String),
    NotPrivate(String),
}

impl ServiceError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported(message.into())
    }

    pub const fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported(_))
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed(msg)
            | Self::Unsupported(msg)
            | Self::Denied(msg)
            | Self::NotPrivate(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for ServiceError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpellMarkKind {
    Misspelled,
    BracketError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpellMark {
    pub range: Range<usize>,
    pub kind: SpellMarkKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellCheckStatus {
    Ready,
    Pending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpellWordTier {
    User,
    Project,
}

/// `suggestions` and `check_text_into(..., wait = true, ...)` may block on dictionary I/O or CPU
/// and must run off the UI thread. Calling `check_text_into(..., wait = false, ...)` is
/// non-blocking and returns [`SpellCheckStatus::Pending`] while a dictionary loads.
pub trait SpellChecker: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn ready(&self) -> bool;

    fn check_word(&self, word: &str) -> bool;

    /// Appends marks for `text` into caller-owned `out` without replacing its allocation.
    fn check_text_into(
        &self,
        text: &str,
        format: SubtitleFormat,
        check_spelling: bool,
        wait: bool,
        out: &mut Vec<SpellMark>,
    ) -> SpellCheckStatus;

    fn suggestions(&self, word: &str, neighbours: &[&str], max: usize) -> Vec<String>;

    fn add_word(&self, word: &str, tier: SpellWordTier) -> bool;

    fn active_language(&self) -> Option<String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSpellChecker;

impl SpellChecker for NoopSpellChecker {
    fn is_noop(&self) -> bool {
        true
    }

    fn ready(&self) -> bool {
        false
    }

    fn check_word(&self, _word: &str) -> bool {
        true
    }

    fn check_text_into(
        &self,
        _text: &str,
        _format: SubtitleFormat,
        _check_spelling: bool,
        _wait: bool,
        _out: &mut Vec<SpellMark>,
    ) -> SpellCheckStatus {
        SpellCheckStatus::Ready
    }

    fn suggestions(&self, _word: &str, _neighbours: &[&str], _max: usize) -> Vec<String> {
        Vec::new()
    }

    fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        false
    }

    fn active_language(&self) -> Option<String> {
        None
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleDirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SubtitleRenderCost {
    pub events: u32,
    pub images: u32,
    pub area: u64,
    pub blurred: u32,
    pub vector_clips: u32,
    pub render_ms: f64,
    pub count_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SubtitleRenderStatus {
    Unchanged,
    Empty {
        cleared_rect: Option<SubtitleDirtyRect>,
    },
    Rendered {
        drawn_bounds: SubtitleDirtyRect,
        upload_rect: SubtitleDirtyRect,
        image_count: usize,
        cost: Option<SubtitleRenderCost>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleRenderConfig {
    pub frame_width: u32,
    pub frame_height: u32,
    pub storage_width: u32,
    pub storage_height: u32,
    pub window: Option<SubtitleDirtyRect>,
    pub system_fonts: bool,
    pub default_family: Option<String>,
    pub count_cost: bool,
}

impl Default for SubtitleRenderConfig {
    fn default() -> Self {
        Self {
            frame_width: 1280,
            frame_height: 720,
            storage_width: 1280,
            storage_height: 720,
            window: None,
            system_fonts: true,
            default_family: None,
            count_cost: false,
        }
    }
}

/// Caller-owned persistent premultiplied RGBA8 surface updated in place by [`SubtitleRenderer::render_into`].
pub struct SubtitleSurface<'a> {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: usize,
    pub rgba8_premul: &'a mut [u8],
}

/// Stateful subtitle renderer instance.
///
/// Owned exclusively by a single worker thread (`Send + 'static`). `configure`, `set_script`, and
/// `render_into` may block on font resolution, shaping, and rasterization and must run off the UI
/// thread. `render_into` writes into a caller-owned buffer with zero per-frame allocations in
/// steady state.
pub trait SubtitleRenderer: Send + 'static {
    fn configure(&mut self, cfg: &SubtitleRenderConfig) -> Result<(), ServiceError>;

    fn add_memory_font(&mut self, name: &str, bytes: &Arc<[u8]>);

    fn clear_memory_fonts(&mut self);

    fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError>;

    fn render_into(
        &mut self,
        pts_ms: i64,
        prev_dirty: Option<SubtitleDirtyRect>,
        surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError>;
}

/// Thread-safe factory creating independent [`SubtitleRenderer`] instances per video panel or export worker.
///
/// `create` may initialize platform font providers and block; call off the UI thread.
pub trait SubtitleRendererFactory: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSubtitleRenderer;

impl SubtitleRenderer for NoopSubtitleRenderer {
    fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
        Ok(())
    }

    fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}

    fn clear_memory_fonts(&mut self) {}

    fn set_script(&mut self, _ass_bytes: &[u8]) -> Result<(), ServiceError> {
        Ok(())
    }

    fn render_into(
        &mut self,
        _pts_ms: i64,
        _prev_dirty: Option<SubtitleDirtyRect>,
        _surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError> {
        Ok(SubtitleRenderStatus::Empty { cleared_rect: None })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSubtitleRendererFactory;

impl SubtitleRendererFactory for NoopSubtitleRendererFactory {
    fn is_noop(&self) -> bool {
        true
    }

    fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
        Ok(Box::new(NoopSubtitleRenderer))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombineOp {
    Unite,
    Subtract,
    Intersect,
    Exclude,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinType {
    Miter,
    Round,
    Square,
}

/// Polygon boolean and offset engine.
///
/// Complex contours may be CPU-intensive; call off the UI thread for batch operations.
pub trait ShapeClipper: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn combine(&self, a: &[Vec<Point>], b: &[Vec<Point>], op: CombineOp) -> Vec<Vec<Point>>;

    fn offset(
        &self,
        contours: &[Vec<Point>],
        delta: f64,
        join: JoinType,
        miter_limit: f64,
    ) -> Vec<Vec<Point>>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopShapeClipper;

impl ShapeClipper for NoopShapeClipper {
    fn is_noop(&self) -> bool {
        true
    }

    fn combine(&self, a: &[Vec<Point>], _b: &[Vec<Point>], _op: CombineOp) -> Vec<Vec<Point>> {
        a.to_vec()
    }

    fn offset(
        &self,
        contours: &[Vec<Point>],
        _delta: f64,
        _join: JoinType,
        _miter_limit: f64,
    ) -> Vec<Vec<Point>> {
        contours.to_vec()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegexFlags {
    pub case_insensitive: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexMatch {
    pub range: Range<usize>,
    pub groups: Vec<Option<Range<usize>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexCompileError {
    pub message: String,
    pub offset: Option<usize>,
}

impl RegexCompileError {
    pub fn new(message: impl Into<String>, offset: Option<usize>) -> Self {
        Self {
            message: message.into(),
            offset,
        }
    }
}

impl fmt::Display for RegexCompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.offset {
            Some(off) => write!(f, "{} (at offset {off})", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for RegexCompileError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegexMatchError {
    MatchLimit,
    HeapLimit,
    Failed(String),
}

impl fmt::Display for RegexMatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MatchLimit => f.write_str("regex match limit exceeded"),
            Self::HeapLimit => f.write_str("regex heap limit exceeded"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for RegexMatchError {}

/// Compiled regular expression returned by [`RegexEngine::compile`].
///
/// Searching large documents may block on CPU; run multi-line scans off the UI thread.
pub trait CompiledRegex: Send + Sync + 'static {
    fn find_at(&self, text: &str, start: usize) -> Result<Option<RegexMatch>, RegexMatchError>;
}

/// Regular expression engine.
///
/// `compile` (including JIT compilation) may block on CPU and must be called off the UI thread.
pub trait RegexEngine: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn compile(
        &self,
        pattern: &str,
        flags: RegexFlags,
    ) -> Result<Box<dyn CompiledRegex>, RegexCompileError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopRegexEngine;

impl RegexEngine for NoopRegexEngine {
    fn is_noop(&self) -> bool {
        true
    }

    fn compile(
        &self,
        _pattern: &str,
        _flags: RegexFlags,
    ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
        Err(RegexCompileError::new(
            "regex engine service not installed",
            None,
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MorphToken {
    pub surface: String,
    pub reading: String,
    pub lemma: String,
    pub pos: String,
    pub range: Range<usize>,
}

/// Japanese morphological analyzer.
///
/// `tokenize` may load dictionaries or block on CPU; call off the UI thread.
pub trait MorphAnalyzer: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn is_available(&self) -> bool;

    fn tokenize(&self, text: &str, out: &mut Vec<MorphToken>);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopMorphAnalyzer;

impl MorphAnalyzer for NoopMorphAnalyzer {
    fn is_noop(&self) -> bool {
        true
    }

    fn is_available(&self) -> bool {
        false
    }

    fn tokenize(&self, _text: &str, _out: &mut Vec<MorphToken>) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFaceInfo {
    pub family: String,
    pub style: String,
    pub weight: u16,
    pub italic: bool,
    pub path: Option<PathBuf>,
    pub face_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontQuery {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
}

/// Origin of a memory-backed font blob in [`FontEnvironment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoryFontSource {
    ExternalDirectory,
    DocumentAttachment,
    MkvAttachment,
    ProjectFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryFont {
    pub name: String,
    pub sha256: [u8; 32],
    pub source: MemoryFontSource,
    pub bytes: Arc<[u8]>,
    /// The family, full and PostScript names of its faces.
    pub face_names: Arc<[String]>,
}

/// Immutable snapshot of session-scoped non-system fonts (`#1660`, OVERLAY-9 once-per-drag caching).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontEnvironment {
    pub generation: u64,
    pub memory_fonts: Arc<[MemoryFont]>,
}

impl FontEnvironment {
    /// Whether `name` is one of these fonts, which only the subtitle renderer is given.
    pub fn has_face_named(&self, name: &str) -> bool {
        self.source_of(name).is_some()
    }

    /// Where the font called `name` comes from. `None` when it isn't one of these.
    pub fn source_of(&self, name: &str) -> Option<MemoryFontSource> {
        let is_named = |font: &&MemoryFont| {
            let mut names = font.face_names.iter();
            names.any(|face| face.eq_ignore_ascii_case(name))
        };
        self.memory_fonts
            .iter()
            .find(is_named)
            .map(|font| font.source)
    }

    /// Whether the renderer may draw some of `text` with one of these fonts where `measure` uses an
    /// installed one, because the installed `family` lacks a character.
    pub fn may_fill_in(
        &self,
        measure: &dyn TextMeasurePort,
        family: &str,
        bold: bool,
        italic: bool,
        text: &str,
    ) -> bool {
        let style = TextMeasureStyle {
            font_family: family.to_owned(),
            bold,
            italic,
            ..TextMeasureStyle::default()
        };
        !self.memory_fonts.is_empty() && !text.is_empty() && !measure.covers(&style, text)
    }
}

/// System font enumeration and lookup.
///
/// `list_faces` and `resolve` may block on font-cache scans and must run off the UI thread.
pub trait FontResolver: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn list_faces(&self) -> Vec<FontFaceInfo>;

    fn resolve(&self, query: &FontQuery) -> Option<FontFaceInfo>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopFontResolver;

impl FontResolver for NoopFontResolver {
    fn is_noop(&self) -> bool {
        true
    }

    fn list_faces(&self) -> Vec<FontFaceInfo> {
        Vec::new()
    }

    fn resolve(&self, _query: &FontQuery) -> Option<FontFaceInfo> {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextMeasureStyle {
    pub font_family: String,
    pub font_size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
    pub encoding: i32,
}

impl TextMeasureStyle {
    /// Reads positional ASS v4+ style fields (Name first, as `aegisub.text_extents` passes them).
    pub fn from_ass_style_fields(fields: &[String]) -> Self {
        let mut style = Self::default();
        if let Some(font) = fields.get(1)
            && !font.is_empty()
        {
            style.font_family = font.clone();
        }
        if let Some(size) = fields.get(2).and_then(|s| s.trim().parse::<f64>().ok()) {
            style.font_size = size;
        }
        let flag = |idx: usize| {
            fields
                .get(idx)
                .and_then(|s| s.trim().parse::<i32>().ok())
                .is_some_and(|v| v != 0)
        };
        style.bold = flag(7);
        style.italic = flag(8);
        style.underline = flag(9);
        style.strikeout = flag(10);
        if let Some(sx) = fields.get(11).and_then(|s| s.trim().parse::<f64>().ok()) {
            style.scale_x = sx;
        }
        if let Some(sy) = fields.get(12).and_then(|s| s.trim().parse::<f64>().ok()) {
            style.scale_y = sy;
        }
        if let Some(sp) = fields.get(13).and_then(|s| s.trim().parse::<f64>().ok()) {
            style.spacing = sp;
        }
        if let Some(enc) = fields.get(22).and_then(|s| s.trim().parse::<i32>().ok()) {
            style.encoding = enc;
        }
        style
    }
}

impl Default for TextMeasureStyle {
    fn default() -> Self {
        Self {
            font_family: "Arial".to_owned(),
            font_size: 40.0,
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            scale_x: 100.0,
            scale_y: 100.0,
            spacing: 0.0,
            encoding: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextExtents {
    pub width: f64,
    pub height: f64,
    pub descent: f64,
    pub ext_lead: f64,
}

/// Font-backed text measurement service.
///
/// `measure` and `measure_many` may touch font caches or shaping engines and may block; call off the UI thread for batches.
pub trait TextMeasurePort: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents>;

    /// Whether the font measured for `style` has every character of `text`.
    fn covers(&self, _style: &TextMeasureStyle, _text: &str) -> bool {
        true
    }

    fn measure_many(
        &self,
        style: &TextMeasureStyle,
        texts: &[&str],
        out: &mut Vec<Option<TextExtents>>,
    ) {
        out.clear();
        out.reserve(texts.len());
        for text in texts {
            out.push(self.measure(style, text));
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopTextMeasurePort;

impl TextMeasurePort for NoopTextMeasurePort {
    fn is_noop(&self) -> bool {
        true
    }

    fn measure(&self, _style: &TextMeasureStyle, _text: &str) -> Option<TextExtents> {
        None
    }
}

/// Lowest and highest signed 16-bit PCM sample in each requested time slice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioPeakBuckets {
    pub min: Vec<i16>,
    pub max: Vec<i16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioPeaksError {
    NoAudio,
    Loading,
    TooLongWhileLoading,
}

impl fmt::Display for AudioPeaksError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAudio => f.write_str("no audio loaded"),
            Self::Loading => f.write_str("audio is still loading"),
            Self::TooLongWhileLoading => {
                f.write_str("audio span is too long while peaks are still loading")
            }
        }
    }
}

impl std::error::Error for AudioPeaksError {}

/// Read-only waveform peak query service.
///
/// `peaks` may read cached peak tables or PCM stores and may block; call off the UI thread for batch queries.
pub trait AudioPeaksPort: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn sample_rate(&self) -> Option<u32>;

    fn peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeakBuckets, AudioPeaksError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopAudioPeaksPort;

impl AudioPeaksPort for NoopAudioPeaksPort {
    fn is_noop(&self) -> bool {
        true
    }

    fn sample_rate(&self) -> Option<u32> {
        None
    }

    fn peaks(
        &self,
        _start_ms: i64,
        _end_ms: i64,
        _buckets: usize,
    ) -> Result<AudioPeakBuckets, AudioPeaksError> {
        Err(AudioPeaksError::NoAudio)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GlyphStyle {
    pub family: String,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike_out: bool,
    pub scale_x: f64,
    pub scale_y: f64,
    pub spacing: f64,
}

impl Default for GlyphStyle {
    fn default() -> Self {
        Self {
            family: "Arial".to_owned(),
            size: 40.0,
            bold: false,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: 100.0,
            scale_y: 100.0,
            spacing: 0.0,
        }
    }
}

/// Outlined text as an ASS drawing string (origin at top-left of the line box, baseline at `ascent`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextOutline {
    pub drawing: String,
    pub width: f64,
    pub height: f64,
    pub ascent: f64,
    pub descent: f64,
}

/// Font-backed text outline service.
///
/// `outline` resolves fonts and traces glyph curves and may block; call off the UI thread.
pub trait GlyphOutlinePort: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn outline(&self, style: &GlyphStyle, utf8: &str) -> Option<TextOutline>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopGlyphOutlinePort;

impl GlyphOutlinePort for NoopGlyphOutlinePort {
    fn is_noop(&self) -> bool {
        true
    }

    fn outline(&self, _style: &GlyphStyle, _utf8: &str) -> Option<TextOutline> {
        None
    }
}

/// A port of a plugin's node, as its manifest declares it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodePluginPort {
    pub name: String,
    pub port_type: String,
    /// The JSON value an input has while no wire reaches it.
    pub fallback_json: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodePluginDescriptor {
    pub plugin: String,
    pub plugin_name: String,
    /// The node's id inside its plugin.
    pub node: String,
    pub title: String,
    pub summary: String,
    pub inputs: Vec<NodePluginPort>,
    pub outputs: Vec<NodePluginPort>,
    pub lua_source: String,
}

/// Why none of an installed plugin's nodes can run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodePluginBlock {
    /// Turned off, revoked, or signed with another key than the one it was installed with.
    Off,
    Unreadable {
        node: String,
        file: String,
    },
    TooLarge {
        node: String,
        file: String,
    },
}

/// An installed plugin whose nodes can't run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedNodePlugin {
    pub plugin: String,
    pub plugin_name: String,
    pub block: NodePluginBlock,
}

/// Every installed plugin's nodes, and the plugins whose nodes can't run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodePluginListing {
    pub nodes: Vec<NodePluginDescriptor>,
    pub blocked: Vec<BlockedNodePlugin>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum NodePortType {
    #[default]
    Number = 0,
    Text = 1,
    Colour = 2,
    Alpha = 3,
    Time = 4,
    Point = 5,
    Tags = 6,
    Drawing = 7,
    Bool = 8,
    Units = 9,
    Any = 10,
}

impl NodePortType {
    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Number),
            1 => Some(Self::Text),
            2 => Some(Self::Colour),
            3 => Some(Self::Alpha),
            4 => Some(Self::Time),
            5 => Some(Self::Point),
            6 => Some(Self::Tags),
            7 => Some(Self::Drawing),
            8 => Some(Self::Bool),
            9 => Some(Self::Units),
            10 => Some(Self::Any),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::Text => "Text",
            Self::Colour => "Colour",
            Self::Alpha => "Alpha",
            Self::Time => "Time",
            Self::Point => "Point",
            Self::Tags => "Tags",
            Self::Drawing => "Drawing",
            Self::Bool => "Bool",
            Self::Units => "Units",
            Self::Any => "Any",
        }
    }
}

pub fn is_lua_node_type(port_type: NodePortType) -> bool {
    matches!(
        port_type,
        NodePortType::Number
            | NodePortType::Text
            | NodePortType::Colour
            | NodePortType::Alpha
            | NodePortType::Time
            | NodePortType::Point
            | NodePortType::Tags
            | NodePortType::Bool
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodePortSpec {
    pub name: String,
    pub port_type: NodePortType,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NodeColour {
    pub r: i32,
    pub g: i32,
    pub b: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NodePoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeTags {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeDrawing {
    pub commands: String,
    pub scale: i32,
}

impl Default for NodeDrawing {
    fn default() -> Self {
        Self {
            commands: String::new(),
            scale: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeValue {
    Number(f64),
    Bool(bool),
    Text(String),
    Colour(NodeColour),
    Point(NodePoint),
    Tags(NodeTags),
    Drawing(NodeDrawing),
}

impl Default for NodeValue {
    fn default() -> Self {
        Self::Number(0.0)
    }
}

pub type NodeRows = Vec<Vec<NodeValue>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeCall {
    pub node: String,
    pub code: String,
    pub inputs: Vec<NodePortSpec>,
    pub outputs: Vec<NodePortSpec>,
    pub rows: NodeRows,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeFailure {
    pub message: String,
    pub stops_run: bool,
}

/// Plugin node catalog provider.
///
/// `list_nodes` reads cached plugin metadata and should not block.
pub trait NodePluginProvider: Send + Sync + 'static {
    /// Reads every node's code from disk; call it again only when [`Self::generation`] changed.
    fn list_nodes(&self) -> NodePluginListing;

    fn generation(&self) -> u64;
}

/// Lua node-effect executor.
///
/// `run` crosses an IPC boundary to `hikari-lua-helper` and may block; always call off the UI thread.
pub trait LuaNodeExecutor: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopLuaNodeExecutor;

impl LuaNodeExecutor for NoopLuaNodeExecutor {
    fn is_noop(&self) -> bool {
        true
    }

    fn run(&self, _call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        Err(NodeFailure {
            message: "lua node executor service not installed".to_owned(),
            stops_run: true,
        })
    }
}

/// OS-backed secret storage shared by Source Control, Plugins, and AI.
///
/// `read`, `write`, and `remove` may block on Secret Service D-Bus or Win32 DPAPI I/O; call off the UI thread.
pub trait CredentialStore: Send + Sync + 'static {
    fn is_noop(&self) -> bool {
        false
    }

    fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError>;

    fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError>;

    fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopCredentialStore;

impl CredentialStore for NoopCredentialStore {
    fn is_noop(&self) -> bool {
        true
    }

    fn read(&self, _service: &str, _account: &str) -> Result<Option<String>, ServiceError> {
        Err(ServiceError::unsupported(
            "credential store service not installed",
        ))
    }

    fn write(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), ServiceError> {
        Err(ServiceError::unsupported(
            "credential store service not installed",
        ))
    }

    fn remove(&self, _service: &str, _account: &str) -> Result<bool, ServiceError> {
        Err(ServiceError::unsupported(
            "credential store service not installed",
        ))
    }
}

/// Process-wide container of L0-trait service slots populated by `hikari-app` (L4) with L1/L0 implementations.
///
/// Defaults initialize every slot to a `Noop*` stub so L3 panels compile and run headless tests
/// without `--features vcpkg`. Startup in `hikari-app` must check [`ServiceRegistry::missing`]
/// (or [`ServiceRegistry::missing_excluding`] during incremental 1b bring-up) so no `Noop*` stub
/// ships silently.
#[derive(Clone)]
pub struct ServiceRegistry {
    spell_checker: Arc<dyn SpellChecker>,
    subtitle_renderer: Arc<dyn SubtitleRendererFactory>,
    shape_clipper: Arc<dyn ShapeClipper>,
    regex_engine: Arc<dyn RegexEngine>,
    morph_analyzer: Arc<dyn MorphAnalyzer>,
    font_resolver: Arc<dyn FontResolver>,
    text_measure: Arc<dyn TextMeasurePort>,
    audio_peaks: Arc<dyn AudioPeaksPort>,
    glyph_outlines: Arc<dyn GlyphOutlinePort>,
    lua_node_executor: Arc<dyn LuaNodeExecutor>,
    credential_store: Arc<dyn CredentialStore>,
}

impl Default for ServiceRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceRegistry {
    pub fn new() -> Self {
        Self {
            spell_checker: Arc::new(NoopSpellChecker),
            subtitle_renderer: Arc::new(NoopSubtitleRendererFactory),
            shape_clipper: Arc::new(NoopShapeClipper),
            regex_engine: Arc::new(NoopRegexEngine),
            morph_analyzer: Arc::new(NoopMorphAnalyzer),
            font_resolver: Arc::new(NoopFontResolver),
            text_measure: Arc::new(NoopTextMeasurePort),
            audio_peaks: Arc::new(NoopAudioPeaksPort),
            glyph_outlines: Arc::new(NoopGlyphOutlinePort),
            lua_node_executor: Arc::new(NoopLuaNodeExecutor),
            credential_store: Arc::new(NoopCredentialStore),
        }
    }

    /// Returns the required slot names still backed by a `Noop*` stub.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.spell_checker.is_noop() {
            out.push("spell_checker");
        }
        if self.subtitle_renderer.is_noop() {
            out.push("subtitle_renderer");
        }
        if self.shape_clipper.is_noop() {
            out.push("shape_clipper");
        }
        if self.regex_engine.is_noop() {
            out.push("regex_engine");
        }
        if self.morph_analyzer.is_noop() {
            out.push("morph_analyzer");
        }
        if self.font_resolver.is_noop() {
            out.push("font_resolver");
        }
        if self.text_measure.is_noop() {
            out.push("text_measure");
        }
        if self.audio_peaks.is_noop() {
            out.push("audio_peaks");
        }
        if self.glyph_outlines.is_noop() {
            out.push("glyph_outlines");
        }
        if self.lua_node_executor.is_noop() {
            out.push("lua_node_executor");
        }
        if self.credential_store.is_noop() {
            out.push("credential_store");
        }
        out
    }

    /// Returns missing required slots excluding explicitly allowed pending slots.
    pub fn missing_excluding(&self, allowed_pending: &[&str]) -> Vec<&'static str> {
        self.missing()
            .into_iter()
            .filter(|slot| !allowed_pending.contains(slot))
            .collect()
    }

    pub fn with_spell_checker(mut self, service: Arc<dyn SpellChecker>) -> Self {
        self.spell_checker = service;
        self
    }

    pub fn with_subtitle_renderer(mut self, service: Arc<dyn SubtitleRendererFactory>) -> Self {
        self.subtitle_renderer = service;
        self
    }

    pub fn with_shape_clipper(mut self, service: Arc<dyn ShapeClipper>) -> Self {
        self.shape_clipper = service;
        self
    }

    pub fn with_regex_engine(mut self, service: Arc<dyn RegexEngine>) -> Self {
        self.regex_engine = service;
        self
    }

    pub fn with_morph_analyzer(mut self, service: Arc<dyn MorphAnalyzer>) -> Self {
        self.morph_analyzer = service;
        self
    }

    pub fn with_font_resolver(mut self, service: Arc<dyn FontResolver>) -> Self {
        self.font_resolver = service;
        self
    }

    pub fn with_text_measure(mut self, service: Arc<dyn TextMeasurePort>) -> Self {
        self.text_measure = service;
        self
    }

    pub fn with_audio_peaks(mut self, service: Arc<dyn AudioPeaksPort>) -> Self {
        self.audio_peaks = service;
        self
    }

    pub fn with_glyph_outlines(mut self, service: Arc<dyn GlyphOutlinePort>) -> Self {
        self.glyph_outlines = service;
        self
    }

    pub fn with_lua_node_executor(mut self, service: Arc<dyn LuaNodeExecutor>) -> Self {
        self.lua_node_executor = service;
        self
    }

    pub fn with_credential_store(mut self, service: Arc<dyn CredentialStore>) -> Self {
        self.credential_store = service;
        self
    }

    pub fn spell_checker(&self) -> &Arc<dyn SpellChecker> {
        &self.spell_checker
    }

    pub fn subtitle_renderer(&self) -> &Arc<dyn SubtitleRendererFactory> {
        &self.subtitle_renderer
    }

    pub fn shape_clipper(&self) -> &Arc<dyn ShapeClipper> {
        &self.shape_clipper
    }

    pub fn regex_engine(&self) -> &Arc<dyn RegexEngine> {
        &self.regex_engine
    }

    pub fn morph_analyzer(&self) -> &Arc<dyn MorphAnalyzer> {
        &self.morph_analyzer
    }

    pub fn font_resolver(&self) -> &Arc<dyn FontResolver> {
        &self.font_resolver
    }

    pub fn text_measure(&self) -> &Arc<dyn TextMeasurePort> {
        &self.text_measure
    }

    pub fn audio_peaks(&self) -> &Arc<dyn AudioPeaksPort> {
        &self.audio_peaks
    }

    pub fn glyph_outlines(&self) -> &Arc<dyn GlyphOutlinePort> {
        &self.glyph_outlines
    }

    pub fn lua_node_executor(&self) -> &Arc<dyn LuaNodeExecutor> {
        &self.lua_node_executor
    }

    pub fn credential_store(&self) -> &Arc<dyn CredentialStore> {
        &self.credential_store
    }
}
