#![forbid(unsafe_code)]

pub mod clock;
pub mod confined_start;
pub mod editor;
pub mod media_index;
pub mod problems;
pub mod sandbox;
pub mod services;
pub mod timeline;
pub mod viewport;

pub use clock::{PlaybackClock, PlaybackRangeUs};
pub use confined_start::{StartRefusal, passed_on_environment, start_confined, start_host};
pub use editor::{EditorField, EditorFocusChannel, EditorFocusRequest, TextOffsetSpace};
pub use media_index::MediaIndex;
pub use problems::{
    ComparisonSnapshot, LineComparisonMarks, MarkColour, ProblemCounts, ProblemFix, ProblemMarker,
    ProblemMarkersSnapshot, ProblemMarkersStore, ProblemSeverity, RowMark, RowMarkKind,
    RowMarksSnapshot, RowMarksStore,
};
pub use sandbox::{
    AgentPipe, PipeConnection, ProcessHandle, ProcessStart, Sandbox, SandboxCoverage,
    SandboxLauncher, SandboxProfile, StartedProcess,
};
pub use services::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, BlockedNodePlugin, CombineOp, CompiledRegex,
    CompletionItem, CredentialStore, EditorCompletionProvider, FontDiagnostic, FontEnvironment,
    FontFaceInfo, FontQuery, FontResolver, GlyphOutlinePort, GlyphStyle, HoverInfo, JoinType,
    LuaNodeExecutor, MemoryFont, MemoryFontSource, MorphAnalyzer, MorphToken, NodeCall, NodeColour,
    NodeDrawing, NodeFailure, NodeParamValue, NodePluginBlock, NodePluginDescriptor,
    NodePluginListing, NodePluginPort, NodePluginProvider, NodePoint, NodePortSpec, NodePortType,
    NodeRows, NodeTags, NodeValue, NoopAudioPeaksPort, NoopCredentialStore,
    NoopEditorCompletionProvider, NoopFontResolver, NoopGlyphOutlinePort, NoopLuaNodeExecutor,
    NoopMorphAnalyzer, NoopNodePluginProvider, NoopRegexEngine, NoopShapeClipper, NoopSpellChecker,
    NoopSubtitleRenderer, NoopSubtitleRendererFactory, NoopTextMeasurePort, RegexCompileError,
    RegexEngine, RegexFlags, RegexMatch, RegexMatchError, RegexSyntax, SERVICE_SLOTS, ServiceError,
    ServiceRegistry, ShapeClipper, SpellCheckStatus, SpellChecker, SpellMark, SpellMarkKind,
    SpellWordTier, SubtitleAtlas, SubtitleAtlasQuad, SubtitleAtlasStatus, SubtitleDirtyRect,
    SubtitleRenderConfig, SubtitleRenderCost, SubtitleRenderStatus, SubtitleRenderer,
    SubtitleRendererFactory, SubtitleSurface, TextExtents, TextMeasurePort, TextMeasureStyle,
    TextOutline, is_lua_node_type,
};
pub use timeline::{
    AudioMetadata, AudioTrackMeta, ChapterMarker, MediaTimeline, Timecodes, VideoMetadata,
};
pub use viewport::{Point2D, Rect2D, VideoViewport};
