#![forbid(unsafe_code)]

pub mod clock;
pub mod confined_start;
pub mod editor;
pub mod media_index;
pub mod problems;
pub mod sandbox;
pub mod services;
pub mod timebase;
pub mod timeline;
pub mod viewport;

pub use clock::{PlaybackClock, PlaybackRangeUs};
pub use confined_start::{StartRefusal, passed_on_environment, start_confined, start_host};
pub use editor::{EditorField, EditorFocusChannel, EditorFocusRequest, TextOffsetSpace};
pub use media_index::MediaIndex;
pub use problems::{
    MarkColour, ProblemCounts, ProblemFix, ProblemMarker, ProblemMarkersSnapshot,
    ProblemMarkersStore, ProblemSeverity, RowMark, RowMarkKind, RowMarksSnapshot, RowMarksStore,
};
pub use sandbox::{
    AgentPipe, PipeConnection, ProcessHandle, ProcessStart, Sandbox, SandboxCoverage,
    SandboxLauncher, SandboxProfile, StartedProcess,
};
pub use services::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, BlockedNodePlugin, CombineOp, CompiledRegex,
    CredentialStore, FontEnvironment, FontFaceInfo, FontQuery, FontResolver, GlyphOutlinePort,
    GlyphStyle, JoinType, LuaNodeExecutor, MemoryFont, MemoryFontSource, MorphAnalyzer, MorphToken,
    NodeCall, NodeColour, NodeDrawing, NodeFailure, NodePluginBlock, NodePluginDescriptor,
    NodePluginListing, NodePluginPort, NodePluginProvider, NodePoint, NodePortSpec, NodePortType,
    NodeRows, NodeTags, NodeValue, NoopAudioPeaksPort, NoopCredentialStore, NoopFontResolver,
    NoopGlyphOutlinePort, NoopLuaNodeExecutor, NoopMorphAnalyzer, NoopRegexEngine,
    NoopShapeClipper, NoopSpellChecker, NoopSubtitleRenderer, NoopSubtitleRendererFactory,
    NoopTextMeasurePort, RegexCompileError, RegexEngine, RegexFlags, RegexMatch, RegexMatchError,
    SERVICE_SLOTS, ServiceError, ServiceRegistry, ShapeClipper, SpellCheckStatus, SpellChecker,
    SpellMark, SpellMarkKind, SpellWordTier, SubtitleDirtyRect, SubtitleRenderConfig,
    SubtitleRenderCost, SubtitleRenderStatus, SubtitleRenderer, SubtitleRendererFactory,
    SubtitleSurface, TextExtents, TextMeasurePort, TextMeasureStyle, TextOutline, is_lua_node_type,
};
pub use timebase::LegacyTimebase;
pub use timeline::{
    AudioMetadata, AudioTrackMeta, ChapterMarker, MediaTimeline, Timecodes, VideoMetadata,
};
pub use viewport::{Point2D, Rect2D, VideoViewport};
