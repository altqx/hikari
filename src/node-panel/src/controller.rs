use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::{with_bundled_i18n, words};
use hikari_automation::SharedLuaTrust;
use hikari_document::{DocumentSession, SessionSerial, SubtitleDocument};
use hikari_hss_generate::{LuaCodeId, LuaPermission, lua_codes};
use hikari_hss_session::HssBinding;
use hikari_i18n::{FluentArgs, I18n};
use hikari_node_effects::karaoke_layout::Resolution;
use hikari_node_effects::{
    AudioPeaksInput, DocumentGraph, FieldKind, FieldSpec, FileRun, FsImageSource, GraphEnd,
    GraphFrame, GraphNode, GraphProblem, GraphTarget, GraphWire, ImageSourcePort, InsertOrigin,
    NODE_GRAPH_FORMAT, NodeEffectCache, NodeEffectOptions, NodeEffectProblem, NodeEffectProgress,
    NodeEffectRun, NodeGraph, NodeGraphLibrary, NodeSpec, NodeValueTrace, PortSpec, PortType,
    ProblemSeverity, TagValueKind, TemplateExportResult, TemplateFormat, TextureLook, WireRefusal,
    add_graph, apply_node_effect_session, card_fields, copied_nodes, delete_graph, document_graphs,
    edit_graph, export_template_lines_session, field_spec, file_run, flatten_graph,
    folds_unwired_outputs, format_image_file_hss, free_graph_name, free_node_id, graph_at,
    graph_candidates, graph_source, graph_text, grouped_nodes, hash_image_bytes, holds_lua,
    input_label, is_generated_by, is_graph_name, is_lua_node, is_same_source,
    is_typesetting_source, laid_out_graph, line_ref_in, lines_with_a_maker, node_catalogue,
    node_field, node_graph_presets, node_ports, node_spec, node_tag_names, node_tag_spec,
    nodes_in_frame, parse_graph, parse_image_file_field, plugin_nodes, plugin_of_node_type,
    port_type_name, port_type_named, port_types_connect, project_node_graph_folder, reads_input,
    rename_graph, run_node_effect, runs_its_own_graphs, set_graph_style, stored_choice,
    strip_image_file_hash, typesetting_graphs, validate_graph, wire_refusal, with_field_on_nodes,
    with_frame, with_frame_moved, with_frame_renamed, with_frame_reshaped, with_graph_at,
    with_input_shown, with_node_disconnected, with_node_on_wire, with_node_renamed,
    with_nodes_bypassed, with_nodes_collapsed, with_nodes_moved, with_pasted, with_reroute,
    with_reroute_moved, with_snippet, with_wire, without_frame, without_node, without_reroute,
};
use hikari_seams::{
    AudioPeaksPort, GlyphOutlinePort, LuaNodeExecutor, NodeCall, NodePortSpec, NodePortType,
    NodeValue, TextMeasurePort,
};
use hikari_settings::{MemoryStorage, Settings};
use hikari_shell::{GuideSurface, guide_url};
use hikari_subtitle::{Line, LineId, Record, SectionKind, SharedLine};
use serde_json::{Map, Value};

use crate::catalogue_text::{
    calculate_note, choice_group_title, choice_title, field_display_name, node_category_title,
    node_field_summary, node_summary, node_title,
};
use crate::field_values::{
    TagFieldMeta, active_tag_spec, field_json, field_refusal, kind_name, meta_for_tag,
    node_name_refusal, point_slots, range_text, tag_field_meta, tag_kind_name, unit_text,
    with_own_slots,
};

const RECENT_LIMIT: usize = 5;
const COMPARE_HOLD_MS: i64 = 300;
const EXPORT_FORMAT_KEY: &str = "nodeEffects.exportFormat";

const PRESET_TEXT_IDS: &[(&str, &str, &str)] = &[
    (
        "01-classic-fill.ass",
        "template-editor-classic-fill",
        "template-editor-the-karaoke-fills-from-left",
    ),
    (
        "02-staggered-fade.ass",
        "template-editor-staggered-fade",
        "template-editor-syllables-fade-in-one-after",
    ),
    (
        "03-colour-sweep.ass",
        "template-editor-colour-sweep",
        "template-editor-a-second-colour-wipes-across",
    ),
    (
        "04-scale-pop.ass",
        "template-editor-scale-pop",
        "template-editor-each-syllable-swells-as-it",
    ),
    (
        "05-bounce.ass",
        "template-editor-bounce",
        "template-editor-each-syllable-hops-up-and",
    ),
    (
        "06-glow.ass",
        "template-editor-glow",
        "template-editor-a-soft-halo-flares-behind",
    ),
    (
        "07-sparkles.ass",
        "template-editor-sparkles",
        "template-editor-small-sparks-scatter-from-each",
    ),
    (
        "08-echo.ass",
        "template-editor-echo",
        "template-editor-a-copy-of-each-syllable",
    ),
    (
        "09-falling-letters.ass",
        "template-editor-falling-letters",
        "template-editor-letters-drop-into-place-one",
    ),
    (
        "10-palette.ass",
        "template-editor-colour-per-line",
        "template-editor-lines-take-turns-through-a",
    ),
    (
        "gradient-strips",
        "node-effects-gradient-strips",
        "node-effects-each-line-cut-into-eight",
    ),
    (
        "ring-of-copies",
        "node-effects-ring-of-copies",
        "node-effects-eight-copies-of-each-syllable",
    ),
    (
        "particle-burst",
        "node-effects-particle-burst",
        "node-effects-twelve-copies-of-each-syllable",
    ),
    (
        "audio-pulse",
        "node-effects-audio-pulse",
        "node-effects-each-syllable-grows-with-how",
    ),
    (
        "highlight-flashes",
        "node-effects-highlight-flashes",
        "node-effects-an-outline-flashes-on-each",
    ),
    (
        "paint-and-cloud",
        "node-effects-paint-and-cloud",
        "node-effects-syllables-marked-paint-fill-from",
    ),
    (
        "text-outlines",
        "node-effects-text-outlines",
        "node-effects-each-syllable-is-drawn-as",
    ),
    (
        "striped-letters",
        "node-effects-striped-letters",
        "node-effects-each-syllable-s-letters-are",
    ),
    (
        "noise-fill",
        "node-effects-noise-fill",
        "node-effects-noise-fill-summary",
    ),
    (
        "striped-text",
        "node-effects-striped-text",
        "node-effects-striped-text-summary",
    ),
];

const TYPESETTING_TEXT_IDS: &[(&str, &str, &str)] = &[
    (
        "shake",
        "node-effects-shake",
        "node-effects-one-line-per-frame-step",
    ),
    (
        "typewriter",
        "node-effects-typewriter",
        "node-effects-each-character-appears-after-the",
    ),
    (
        "fade-by-letter",
        "node-effects-fade-by-letter",
        "node-effects-each-character-fades-in-after",
    ),
    (
        "wobble",
        "node-effects-wobble",
        "node-effects-the-characters-rise-and-fall",
    ),
    (
        "bounce",
        "node-effects-bounce",
        "node-effects-each-character-jumps-up-after",
    ),
    (
        "focus-lines",
        "node-effects-focus-lines",
        "node-effects-spikes-at-random-angles-around",
    ),
    (
        "grain",
        "node-effects-grain",
        "node-effects-random-characters-in-the-grain",
    ),
    (
        "chromatic-aberration",
        "node-effects-chromatic-aberration",
        "node-effects-two-coloured-copies-offset-either",
    ),
    (
        "randomove",
        "node-effects-random-move",
        "node-effects-the-line-moves-from-its",
    ),
    (
        "karaoke-to-alpha",
        "node-effects-karaoke-to-alpha",
        "node-effects-each-syllable-appears-at-its",
    ),
];

fn new_graph_node(id: String, node_type: String, at: Option<(f64, f64)>) -> GraphNode {
    GraphNode {
        id,
        node_type,
        fields: Value::Object(Map::new()),
        at,
        bypass: false,
        collapsed: false,
        shown: Vec::new(),
    }
}

fn run_has_errors(run: &NodeEffectRun) -> bool {
    run.problems
        .iter()
        .any(|p| p.severity == ProblemSeverity::Error)
}

/// A finished action the window confirms in a notice; the delete variants offer Undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmation {
    SavedToLibrary { project: bool },
    NotSavedToLibrary { name: String },
    DeletedNodes(usize),
    DeletedGraph { name: String, lines: usize },
}

impl Confirmation {
    pub fn undoable(&self) -> bool {
        !matches!(
            self,
            Self::SavedToLibrary { .. } | Self::NotSavedToLibrary { .. }
        )
    }
}

/// Why a proposed graph or library name is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameProblem {
    Invalid,
    TakenInLibrary,
    TakenInFile,
}

impl NameProblem {
    pub fn message_id(self) -> &'static str {
        match self {
            Self::Invalid => "node-effects-a-graph-name-can-t",
            Self::TakenInLibrary => "node-effects-another-graph-in-this-library",
            Self::TakenInFile => "node-effects-another-graph-in-this-file",
        }
    }
}

/// Why a proposed wire between two ports is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireProblem {
    NoGraph,
    Types { from: PortType, to: PortType },
    Loop,
    SameNode,
    UnknownPort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEntry {
    pub line: LineId,
    pub name: String,
    pub style: String,
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasPortItem {
    pub name: String,
    pub port_type: String,
    pub type_title_id: &'static str,
    pub wired: bool,
    pub constant: String,
    pub changed: bool,
    pub fallback: String,
    pub has_field: bool,
    pub shown: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasCardField {
    pub name: String,
    pub label: String,
    pub kind: String,
    pub text: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasNodeItem {
    pub id: String,
    pub node_type: String,
    pub title: String,
    pub fields: Vec<CanvasCardField>,
    pub code: String,
    pub known: bool,
    pub group: bool,
    pub lua: bool,
    pub folds: bool,
    pub x: f64,
    pub y: f64,
    pub problem: bool,
    pub problem_severity: String,
    pub bypass: bool,
    pub collapsed: bool,
    pub inputs: Vec<CanvasPortItem>,
    pub outputs: Vec<CanvasPortItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasWireItem {
    pub from_node: String,
    pub from_port: String,
    pub to_node: String,
    pub to_port: String,
    pub port_type: String,
    pub via: Vec<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CanvasFrameItem {
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemItem {
    pub node: String,
    pub view_node: String,
    pub port: String,
    pub message: String,
    pub severity: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectChoice {
    pub node: String,
    pub port: String,
    pub title: String,
    pub port_type: String,
}

/// One choice option in a Node inspector Choice dropdown (#1621).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormChoiceItem {
    pub id: String,
    pub label: String,
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormTagRow {
    pub meta: TagFieldMeta,
    pub value: Value,
    pub input: bool,
    pub from: String,
    pub from_node: Option<String>,
    pub from_port: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormFieldRow {
    pub name: String,
    pub label: Option<String>,
    pub kind: String,
    pub value: Option<Value>,
    pub mixed: bool,
    pub choices: Vec<String>,
    pub choice_items: Vec<FormChoiceItem>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub range: String,
    pub unit: String,
    pub suffix: Option<String>,
    pub mono: bool,
    pub code: bool,
    pub changed: bool,
    pub summary: String,
    pub note: Option<String>,
    pub placeholder: Option<String>,
    pub problem: Option<String>,
    pub from: String,
    pub from_node: Option<String>,
    pub from_port: Option<String>,
    /// The wired input's port type, for a `Port` row's marker.
    pub port_type: String,
    pub tag_rows: Vec<FormTagRow>,
    pub styles: Vec<String>,
    pub control: FieldControl,
    /// Has no effect with the node's other fields as they are.
    pub idle: bool,
}

/// How a field is edited, where its kind and range don't say it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FieldControl {
    #[default]
    ByKind,
    /// From 0 to 1, though a typed number may lie outside.
    Slider,
    ComboBox,
}

fn field_control(node_type: &str, field: &str) -> FieldControl {
    match (node_type, field) {
        ("textures.noise", "roughness") | ("textures.adjust", "low" | "high") => {
            FieldControl::Slider
        }
        ("units.texture_levels" | "drawings.trace", "region") => FieldControl::ComboBox,
        _ => FieldControl::ByKind,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WiredInputRow {
    pub name: String,
    pub port_type: String,
    pub from: String,
    pub from_node: Option<String>,
    pub from_port: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormModel {
    pub ids: Vec<String>,
    pub count: usize,
    pub one_type: bool,
    pub node_type: String,
    pub title: String,
    pub fields: Vec<FormFieldRow>,
    pub wired: Vec<WiredInputRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueEntry {
    pub node_type: String,
    pub category: String,
    pub category_title: String,
    pub title: String,
    pub summary: String,
    pub inputs: Vec<(String, String)>,
    pub outputs: Vec<(String, String)>,
    pub inside_groups: bool,
    pub lua: bool,
    pub plugin: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InspectorModel {
    pub id: String,
    pub node_type: String,
    pub title: String,
    pub summary: String,
    pub export_note: Option<String>,
    pub known: bool,
    pub category: String,
    pub group: bool,
    pub lua: bool,
    pub random: bool,
    pub graph_seed: i64,
    pub outputs: Vec<(String, String)>,
    pub values: Vec<(String, String)>,
    pub values_line: usize,
    pub warnings: Vec<ProblemItem>,
    pub emitted_lines: Option<usize>,
    pub emitted_ms: Option<f64>,
    pub texture: Option<Arc<TextureLook>>,
    /// The texture is from an earlier run, as the graph has a problem now.
    pub texture_kept: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLineRow {
    pub line: LineId,
    pub chosen: bool,
    pub actor: String,
    pub number: usize,
    pub text: String,
    pub style: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourcesFilter {
    pub style: String,
    pub text: String,
    pub chosen_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryTier {
    pub tier: String,
    pub graphs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetItem {
    pub tier: String,
    pub name: String,
    pub title: Option<String>,
    pub plugin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginContentGraph {
    pub plugin: String,
    pub plugin_name: String,
    pub title: String,
    pub file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginGraphEntry {
    pub title: String,
    pub file: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginGraphGroup {
    pub name: String,
    pub graphs: Vec<PluginGraphEntry>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastApplySummary {
    pub lines: usize,
    pub sources: usize,
    pub ms: f64,
    pub failed: bool,
    pub changed_meanwhile: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyProgress {
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub blockers: Vec<ProblemItem>,
    pub exported: Option<TemplateExportResult>,
}

#[derive(Debug, Clone, Default)]
struct StoredChoiceState {
    lines: BTreeSet<LineId>,
    graph_text: Option<Vec<u8>>,
    missing: usize,
}

/// Pure hold-vs-toggle compare state machine matching `NodeCompareTests`.
#[derive(Debug, Clone, Default)]
pub struct CompareController {
    pub comparing_source: bool,
    held: bool,
    was_on: bool,
    pressed_ms: i64,
}

impl CompareController {
    pub fn set_comparing(&mut self, on: bool, video_preview: bool) -> bool {
        let next = on && video_preview;
        if self.comparing_source == next {
            return false;
        }
        self.comparing_source = next;
        true
    }

    pub fn key_pressed(&mut self, auto_repeat: bool, video_preview: bool, now_ms: i64) -> bool {
        if auto_repeat || self.held || !video_preview {
            return false;
        }
        self.held = true;
        self.was_on = self.comparing_source;
        self.pressed_ms = now_ms;
        self.set_comparing(true, video_preview)
    }

    pub fn key_released(&mut self, auto_repeat: bool, video_preview: bool, now_ms: i64) -> bool {
        if auto_repeat || !self.held {
            return false;
        }
        self.held = false;
        let held = now_ms.saturating_sub(self.pressed_ms) >= COMPARE_HOLD_MS;
        self.set_comparing(if held { false } else { !self.was_on }, video_preview)
    }

    pub fn cancel_hold(&mut self, video_preview: bool) -> bool {
        if !self.held {
            return false;
        }
        self.held = false;
        self.set_comparing(self.was_on, video_preview)
    }

    pub fn reset(&mut self) {
        self.held = false;
        self.comparing_source = false;
    }
}

type ApplyResultSlot = Arc<Mutex<Option<(NodeEffectRun, Option<NodeEffectRun>)>>>;

struct BackgroundApplyJob {
    run_progress: Arc<NodeEffectProgress>,
    owners_progress: Arc<NodeEffectProgress>,
    session_serial: SessionSerial,
    revision: u64,
    lines: BTreeSet<LineId>,
    result: ApplyResultSlot,
    handle: Option<thread::JoinHandle<()>>,
}

/// The Lua of one state of a session.
type HssCodes = ((SessionSerial, u64), Arc<BTreeSet<LuaCodeId>>);

/// One preview run on a copy of the document, for a background thread.
pub struct PreviewJob {
    document: SubtitleDocument,
    new_document: bool,
    name: String,
    style: String,
    graph: NodeGraph,
    line: LineId,
    source: LineId,
    measure: Option<Arc<dyn TextMeasurePort>>,
    glyphs: Option<Arc<dyn GlyphOutlinePort>>,
    images: Option<Arc<dyn ImageSourcePort>>,
    lua: Option<Arc<dyn LuaNodeExecutor>>,
    trust_lua: bool,
    audio: Option<(Arc<dyn AudioPeaksPort>, String)>,
    video: Option<Resolution>,
    cache: Arc<NodeEffectCache>,
    progress: Arc<NodeEffectProgress>,
    generation: u64,
}

pub struct PreviewResult {
    generation: u64,
    stopped: bool,
    run: NodeEffectRun,
    trace: NodeValueTrace,
}

impl PreviewJob {
    /// Blocks until the run ends or the controller stops it.
    pub fn run(mut self) -> PreviewResult {
        let file_run = file_run(&self.document, self.line, self.graph.seed, [self.source]);
        if let Some(run) = &file_run {
            self.graph.seed = run.seed;
        }
        let file_run = file_run.as_ref();
        let run = self.run_graph(file_run, true, None);
        let mut trace = NodeValueTrace::default();
        if !self.stopped() && run.ran && !run_has_errors(&run) {
            self.run_graph(file_run, false, Some(&mut trace));
        }
        PreviewResult {
            generation: self.generation,
            stopped: self.stopped(),
            run,
            trace,
        }
    }

    fn stopped(&self) -> bool {
        self.progress.stop.load(Ordering::Relaxed)
    }

    fn run_graph(
        &self,
        file_run: Option<&FileRun>,
        cached: bool,
        trace: Option<&mut NodeValueTrace>,
    ) -> NodeEffectRun {
        let options = NodeEffectOptions {
            measure: self.measure.as_deref(),
            lua: self.lua.as_deref(),
            audio: self.audio.as_ref().map(|(port, identity)| AudioPeaksInput {
                port: port.as_ref(),
                identity: identity.clone(),
            }),
            glyphs: self.glyphs.as_deref(),
            images: self.images.as_deref(),
            video: self.video,
            sources: Some(BTreeSet::from([self.source])),
            line_seeds: file_run.map_or_else(BTreeMap::new, |run| run.line_seeds.clone()),
            before_lines: file_run.and_then(|run| run.before_lines.as_ref()),
            trust_lua: self.trust_lua,
            new_document: self.new_document,
            threads: 1,
            cache: cached.then_some(self.cache.as_ref()),
            trace,
            progress: Some(self.progress.as_ref()),
            ..NodeEffectOptions::default()
        };
        run_node_effect(
            &self.document,
            &self.name,
            &self.style,
            &self.graph,
            options,
        )
    }
}

pub type UrlOpener = Box<dyn Fn(&str) -> bool>;
pub type LuaFactory = Box<dyn Fn() -> Arc<dyn LuaNodeExecutor>>;
pub type ClockFn = Box<dyn Fn() -> i64>;

/// Core controller for HikariSub's Node effects mode (port of `NodeEffectsController`).
pub struct NodeEffectsController {
    editable: bool,
    shown: bool,
    preview_on_video: bool,
    trust: SharedLuaTrust,
    hss_lua: LuaPermission,
    hss_codes: RefCell<Option<HssCodes>>,
    written_lua: BTreeSet<LuaCodeId>,
    lua_trusted: bool,
    pending_asks: bool,
    trusted_copy: Option<String>,
    library_folder: Option<PathBuf>,
    project_folder: Option<PathBuf>,
    project_root: Option<PathBuf>,
    document_path: Option<PathBuf>,
    plugin_graphs: Vec<PluginContentGraph>,
    clipboard_text: String,
    video_fps: f64,
    video_resolution: Option<Resolution>,
    measure: Option<Arc<dyn TextMeasurePort>>,
    glyphs: Option<Arc<dyn GlyphOutlinePort>>,
    lua_factory: Option<LuaFactory>,
    lua_port_cached: Option<Arc<dyn LuaNodeExecutor>>,
    audio_port: Option<(Arc<dyn AudioPeaksPort>, String)>,
    url_opener: Option<UrlOpener>,
    compare_clock: Option<ClockFn>,
    settings: Option<Settings<MemoryStorage>>,
    i18n: Option<I18n>,

    seen_serial: Option<SessionSerial>,
    seen_revision: Option<u64>,
    graphs: Vec<DocumentGraph>,
    applies_itself: bool,
    current: Option<LineId>,
    graph: Option<NodeGraph>,
    pending: bool,
    edits: u64,
    pending_serial: Option<SessionSerial>,
    pending_base: Option<Vec<u8>>,
    path: Vec<String>,
    unreadable: String,
    newer_format: bool,
    selection: Vec<String>,
    recent: Vec<String>,

    sources: Vec<LineId>,
    source: Option<LineId>,
    source_selection: BTreeSet<LineId>,
    targets: BTreeSet<LineId>,
    candidates: Vec<LineId>,
    /// No candidates of a typesetting graph, as an effect or motion makes their Lines.
    taken: BTreeSet<LineId>,
    choices: BTreeMap<LineId, StoredChoiceState>,
    grid_selection: BTreeSet<LineId>,
    seen_active: Option<LineId>,

    preview: Option<NodeEffectRun>,
    trace: NodeValueTrace,
    textures: BTreeMap<String, Arc<TextureLook>>,
    run_problems: Vec<NodeEffectProblem>,
    run_failed: bool,
    preview_kept: bool,
    preview_seconds: f64,
    cache: Arc<NodeEffectCache>,
    last_apply: Option<LastApplySummary>,
    dropped_apply: BTreeSet<LineId>,
    picking_point: String,
    export_notice: Option<usize>,
    last_confirmation: Option<Confirmation>,
    compare: CompareController,

    applying: Option<BackgroundApplyJob>,
    preview_running: Option<Arc<NodeEffectProgress>>,
    preview_generation: u64,
    preview_pending: bool,
    preview_due: bool,
    preview_waits: u64,
    previews: u64,
}

impl Default for NodeEffectsController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for NodeEffectsController {
    fn drop(&mut self) {
        self.stop_preview();
        self.stop_applying();
        if let Some(mut job) = self.applying.take()
            && let Some(handle) = job.handle.take()
        {
            let _ = handle.join();
        }
    }
}

impl NodeEffectsController {
    pub fn new() -> Self {
        Self {
            editable: false,
            shown: false,
            preview_on_video: true,
            trust: SharedLuaTrust::default(),
            hss_lua: LuaPermission::Denied,
            hss_codes: RefCell::default(),
            written_lua: BTreeSet::new(),
            lua_trusted: false,
            pending_asks: false,
            trusted_copy: None,
            library_folder: None,
            project_folder: None,
            project_root: None,
            document_path: None,
            plugin_graphs: Vec::new(),
            clipboard_text: String::new(),
            video_fps: 0.0,
            video_resolution: None,
            measure: None,
            glyphs: None,
            lua_factory: None,
            lua_port_cached: None,
            audio_port: None,
            url_opener: None,
            compare_clock: None,
            settings: None,
            i18n: None,
            seen_serial: None,
            seen_revision: None,
            graphs: Vec::new(),
            applies_itself: false,
            current: None,
            graph: None,
            pending: false,
            edits: 0,
            pending_serial: None,
            pending_base: None,
            path: Vec::new(),
            unreadable: String::new(),
            newer_format: false,
            selection: Vec::new(),
            recent: Vec::new(),
            sources: Vec::new(),
            source: None,
            source_selection: BTreeSet::new(),
            targets: BTreeSet::new(),
            candidates: Vec::new(),
            taken: BTreeSet::new(),
            choices: BTreeMap::new(),
            grid_selection: BTreeSet::new(),
            seen_active: None,
            preview: None,
            trace: NodeValueTrace::default(),
            textures: BTreeMap::new(),
            run_problems: Vec::new(),
            run_failed: false,
            preview_kept: false,
            preview_seconds: 0.0,
            cache: Arc::new(NodeEffectCache::new()),
            last_apply: None,
            dropped_apply: BTreeSet::new(),
            picking_point: String::new(),
            export_notice: None,
            last_confirmation: None,
            compare: CompareController::default(),
            applying: None,
            preview_running: None,
            preview_generation: 0,
            preview_pending: false,
            preview_due: false,
            preview_waits: 0,
            previews: 0,
        }
    }

    pub fn set_editable(&mut self, editable: bool) {
        self.editable = editable;
    }

    pub fn editable(&self) -> bool {
        self.editable
    }

    pub fn set_i18n(&mut self, i18n: I18n) {
        self.i18n = Some(i18n);
    }

    pub fn set_settings(&mut self, settings: Settings<MemoryStorage>) {
        self.settings = Some(settings);
    }

    pub fn set_library_folder(&mut self, folder: PathBuf) {
        self.library_folder = Some(folder);
    }

    pub fn set_project_folder(&mut self, project: Option<&Path>) {
        self.project_root = project.map(Path::to_path_buf);
        self.project_folder = project.map(project_node_graph_folder);
    }

    pub fn set_document_path(&mut self, path: Option<&Path>) {
        let next = path.map(Path::to_path_buf);
        if self.document_path == next {
            return;
        }
        self.document_path = next;
        if self.uses_images() {
            self.schedule_preview();
        }
    }

    fn image_source(&self) -> Option<Arc<dyn ImageSourcePort>> {
        let file = self
            .document_path
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())?;
        let abs = std::path::absolute(file).ok();
        let folder = abs
            .as_deref()
            .and_then(Path::parent)
            .or_else(|| file.parent())
            .unwrap_or(Path::new("."));
        Some(Arc::new(FsImageSource::new(
            folder,
            self.project_root.as_deref(),
        )))
    }

    pub fn has_project_library(&self) -> bool {
        self.project_folder.is_some()
    }

    pub fn set_plugin_graphs(&mut self, graphs: Vec<PluginContentGraph>) {
        self.plugin_graphs = graphs;
    }

    pub fn set_measure(&mut self, measure: Option<Arc<dyn TextMeasurePort>>) {
        self.stop_preview();
        self.measure = measure;
    }

    pub fn set_glyphs(&mut self, glyphs: Option<Arc<dyn GlyphOutlinePort>>) {
        self.glyphs = glyphs;
    }

    pub fn set_lua_factory(&mut self, factory: Option<LuaFactory>) {
        self.lua_factory = factory;
        self.lua_port_cached = None;
    }

    pub fn set_audio_port(&mut self, audio: Option<(Arc<dyn AudioPeaksPort>, String)>) {
        let heard = |audio: &Option<(Arc<dyn AudioPeaksPort>, String)>| {
            audio.as_ref().map(|(_, identity)| identity.clone())
        };
        let changed = heard(&self.audio_port) != heard(&audio);
        self.audio_port = audio;
        if changed && self.uses_audio() {
            self.schedule_preview();
        }
    }

    pub fn set_video_fps(&mut self, fps: f64) {
        self.video_fps = fps;
    }

    pub fn set_video_resolution(&mut self, res: Option<Resolution>) {
        if self.video_resolution != res {
            self.video_resolution = res;
            self.schedule_preview();
        }
    }

    pub fn set_url_opener(&mut self, opener: UrlOpener) {
        self.url_opener = Some(opener);
    }

    pub fn set_compare_clock(&mut self, clock: ClockFn) {
        self.compare_clock = Some(clock);
    }

    pub fn set_clipboard_text(&mut self, text: impl Into<String>) {
        self.clipboard_text = text.into();
    }

    pub fn clipboard_text(&self) -> &str {
        &self.clipboard_text
    }

    pub fn take_confirmation(&mut self) -> Option<Confirmation> {
        self.last_confirmation.take()
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn set_shown(&mut self, shown: bool, session: Option<&mut DocumentSession>) {
        if self.shown == shown {
            return;
        }
        self.shown = shown;
        if !shown {
            if let Some(s) = session {
                self.commit(s);
            }
            self.stop_preview();
            self.compare.reset();
        } else if let Some(s) = session {
            self.grid_selection = s.selection().selected.clone();
            self.refresh(s);
            self.schedule_preview();
        }
    }

    pub fn refresh(&mut self, session: &DocumentSession) {
        let serial = session.serial();
        if self.seen_serial != Some(serial) {
            self.start_over(Some(serial));
        }
        if self.pending && self.pending_overwritten(session) {
            self.drop_pending();
        }
        if self.seen_revision == Some(session.revision())
            && (!self.graphs.is_empty() == self.current.is_some())
        {
            self.check_trust(session);
            if self.follow_active_line(session) {
                self.schedule_preview();
            }
            return;
        }
        self.seen_revision = Some(session.revision());
        self.reload(session);
    }

    /// Shows the current graph with the node types that exist now.
    pub fn catalogue_changed(&mut self, session: &DocumentSession) {
        self.cache = Arc::default();
        self.reload(session);
    }

    fn start_over(&mut self, serial: Option<SessionSerial>) {
        self.drop_pending();
        self.stop_preview();
        self.compare.reset();
        self.seen_serial = serial;
        self.seen_revision = None;
        self.current = None;
        self.graph = None;
        self.path.clear();
        self.selection.clear();
        self.source = None;
        self.source_selection.clear();
        self.preview = None;
        self.cache.clear();
        self.seen_active = None;
        self.choices.clear();
        self.targets.clear();
        self.last_apply = None;
        self.dropped_apply.clear();
    }

    /// Shows no graphs: the document closed and no other took its place.
    pub fn document_closed(&mut self) {
        self.start_over(None);
        self.graphs.clear();
        self.unreadable.clear();
        self.newer_format = false;
        self.sources.clear();
        self.candidates.clear();
        self.taken.clear();
        self.trace = NodeValueTrace::default();
        self.textures.clear();
        self.run_problems.clear();
        self.run_failed = false;
    }

    fn graph_line_text(&self, doc: &SubtitleDocument) -> Option<Vec<u8>> {
        graph_source(doc, self.current?)
    }

    fn pending_overwritten(&self, session: &DocumentSession) -> bool {
        self.pending_serial != Some(session.serial())
            || self.graph_line_text(session.document()) != self.pending_base
    }

    fn drop_pending(&mut self) {
        self.pending = false;
        self.pending_asks = false;
        self.pending_base = None;
    }

    pub fn has_pending_edit(&self) -> bool {
        self.pending
    }

    /// Goes up with every graph edit, so the wait before a commit can start again.
    pub fn edits(&self) -> u64 {
        self.edits
    }

    fn current_graph(&self) -> Option<&DocumentGraph> {
        let id = self.current?;
        self.graphs.iter().find(|g| g.line == id)
    }

    pub fn view(&self) -> Option<NodeGraph> {
        self.graph.as_ref().and_then(|g| graph_at(g, &self.path))
    }

    pub fn graphs(&self) -> Vec<GraphEntry> {
        self.graphs
            .iter()
            .map(|g| GraphEntry {
                line: g.line,
                name: g.name.clone(),
                style: g.style.clone(),
                readable: g.graph.is_ok(),
            })
            .collect()
    }

    pub fn current(&self) -> Option<LineId> {
        self.current
    }

    pub fn set_current(&mut self, id: LineId, session: &mut DocumentSession) {
        if self.current == Some(id) {
            return;
        }
        self.commit(session);
        if !self.graphs.iter().any(|g| g.line == id) {
            return;
        }
        self.current = Some(id);
        self.path.clear();
        self.selection.clear();
        self.seen_active = None;
        self.dismiss_export_notice();
        self.compare.reset();
        self.reload(session);
    }

    pub fn has_graph(&self) -> bool {
        self.graph.is_some()
    }

    pub fn name(&self) -> String {
        self.current_graph()
            .map(|g| g.name.clone())
            .unwrap_or_default()
    }

    pub fn style(&self) -> String {
        self.current_graph()
            .map(|g| g.style.clone())
            .unwrap_or_default()
    }

    pub fn all_styles(&self) -> bool {
        self.graph.as_ref().is_some_and(|g| g.all_styles)
    }

    pub fn typesetting(&self) -> bool {
        self.graph
            .as_ref()
            .is_some_and(|g| g.target == GraphTarget::Lines)
    }

    pub fn seed(&self) -> i64 {
        self.graph.as_ref().map_or(0, |g| g.seed)
    }

    pub fn unreadable(&self) -> &str {
        &self.unreadable
    }

    pub fn newer_format(&self) -> bool {
        self.newer_format
    }

    pub fn path(&self) -> &[String] {
        &self.path
    }

    pub fn selection(&self) -> &[String] {
        &self.selection
    }

    pub fn selected(&self) -> Option<&str> {
        self.selection.first().map(String::as_str)
    }

    pub fn set_selection(&mut self, nodes: Vec<String>) {
        self.selection = nodes;
    }

    pub fn recent(&self) -> Vec<(String, String)> {
        self.recent
            .iter()
            .map(|t| (t.clone(), node_title(t, self.i18n.as_ref())))
            .collect()
    }

    fn add_recent(&mut self, node_type: &str) {
        self.recent.retain(|t| t != node_type);
        self.recent.insert(0, node_type.to_owned());
        self.recent.truncate(RECENT_LIMIT);
    }

    pub fn styles(&self, doc: &SubtitleDocument) -> Vec<String> {
        let mut out = Vec::new();
        for section in &doc.parts().sections {
            if section.kind == SectionKind::Styles {
                for rec in section.records.iter() {
                    if let Record::Style(st) = rec {
                        out.push(String::from_utf8_lossy(&st.name).into_owned());
                    }
                }
            }
        }
        out
    }

    fn reload(&mut self, session: &DocumentSession) {
        let doc = session.document();
        self.graphs = document_graphs(doc);
        self.applies_itself = runs_its_own_graphs(doc);
        if self.current_graph().is_none() {
            self.current = self.graphs.first().map(|g| g.line);
        }
        self.unreadable.clear();
        self.newer_format = false;
        if !self.pending {
            if let Some(g) = self.current_graph().cloned() {
                match &g.graph {
                    Ok(parsed) => self.graph = Some(laid_out_graph(parsed.clone())),
                    Err(problem) => {
                        self.graph = None;
                        self.unreadable = problem.message.clone();
                        if let Some(text) = graph_source(doc, g.line)
                            && let Ok(val) = serde_json::from_slice::<Value>(&text)
                            && let Some(fmt) = val.get("format").and_then(Value::as_i64)
                        {
                            self.newer_format = fmt > i64::from(NODE_GRAPH_FORMAT);
                        }
                    }
                }
            } else {
                self.graph = None;
            }
        }
        self.check_trust(session);
        if self.view().is_none() {
            self.path.clear();
        }
        if let Some(v) = self.view() {
            self.selection
                .retain(|id| v.nodes.iter().any(|n| n.id == *id));
        } else {
            self.selection.clear();
        }
        self.update_sources(session);
        self.schedule_preview();
    }

    fn candidate_lines<'a>(&self, doc: &'a SubtitleDocument) -> Vec<&'a Line> {
        let Some(g) = self.current_graph() else {
            return Vec::new();
        };
        let fallback = NodeGraph::default();
        let graph = self.graph.as_ref().unwrap_or(&fallback);
        graph_candidates(doc, &g.style, graph)
    }

    fn resolved_choice(&mut self, doc: &SubtitleDocument) -> StoredChoiceState {
        let Some(g) = self.current_graph().cloned() else {
            return StoredChoiceState::default();
        };
        let text = self.graph_line_text(doc);
        if let Some(existing) = self.choices.get(&g.line)
            && existing.graph_text == text
        {
            return existing.clone();
        }
        let mut state = StoredChoiceState {
            graph_text: text,
            ..StoredChoiceState::default()
        };
        if let Some(graph) = &self.graph {
            let stored = stored_choice(doc, &g.name, &g.style, graph);
            state.lines = stored.lines;
            state.lines.extend(stored.taken);
            state.missing = stored.missing;
            if self.typesetting() {
                for l in self.candidate_lines(doc) {
                    if self.targets.contains(&l.id) {
                        state.lines.insert(l.id);
                    }
                }
                self.targets.clear();
            }
        }
        self.choices.insert(g.line, state.clone());
        state
    }

    fn active_source(&self, session: &DocumentSession) -> Option<LineId> {
        let active = session.selection().active?;
        let g = self.current_graph()?;
        if self.sources.contains(&active) {
            return Some(active);
        }
        if !self.typesetting() {
            return None;
        }
        let line = session.document().line(active)?;
        if is_generated_by(line, &g.name)
            && line.generated_from().0 != 0
            && self.sources.contains(&line.generated_from())
        {
            return Some(line.generated_from());
        }
        let may_run = is_typesetting_source(line) && !(self.applies_itself && line.comment);
        if self.sources.is_empty() && may_run {
            return Some(active);
        }
        None
    }

    fn follow_active_line(&mut self, session: &DocumentSession) -> bool {
        let active = session.selection().active;
        if active == self.seen_active {
            return false;
        }
        self.seen_active = active;
        let Some(src) = self.active_source(session) else {
            return false;
        };
        if Some(src) == self.source {
            return false;
        }
        self.source = Some(src);
        true
    }

    fn update_sources(&mut self, session: &DocumentSession) {
        self.sources.clear();
        self.candidates.clear();
        self.taken.clear();
        let doc = session.document();
        if self.current_graph().is_some() {
            let choice = self.resolved_choice(doc);
            let ts = self.typesetting();
            if ts {
                self.taken = lines_with_a_maker(doc);
            }
            let cands: Vec<LineId> = self
                .candidate_lines(doc)
                .into_iter()
                .map(|l| l.id)
                .collect();
            for id in cands {
                self.candidates.push(id);
                if choice.lines.contains(&id) == ts {
                    self.sources.push(id);
                }
            }
        }
        if self.source.is_none_or(|s| !self.candidates.contains(&s)) {
            self.source = self
                .sources
                .first()
                .copied()
                .or_else(|| self.active_source(session));
        }
        self.follow_active_line(session);
        let cand_set: BTreeSet<LineId> = self.candidates.iter().copied().collect();
        self.source_selection.retain(|id| cand_set.contains(id));
    }

    pub fn set_target_lines(&mut self, lines: BTreeSet<LineId>, session: &mut DocumentSession) {
        self.source_selection.clear();
        self.seen_active = None;
        self.refresh(session);
        if !self.typesetting()
            && let Some(first_ts) = self.graphs.iter().find_map(|g| {
                g.graph
                    .as_ref()
                    .ok()
                    .filter(|ng| ng.target == GraphTarget::Lines)
                    .map(|_| g.line)
            })
        {
            self.set_current(first_ts, session);
        }
        if self.typesetting() {
            self.change_choice(session, |chosen| {
                chosen.extend(lines.iter().copied());
            });
        } else {
            self.targets = lines;
        }
        self.schedule_preview();
    }

    fn change_choice<F>(&mut self, session: &DocumentSession, change: F)
    where
        F: FnOnce(&mut BTreeSet<LineId>),
    {
        if self.graph.is_none() || self.current.is_none() || !self.editable || self.newer_format {
            return;
        }
        let mut chosen: BTreeSet<LineId> = self.sources.iter().copied().collect();
        change(&mut chosen);
        let cur = self.current.unwrap();
        let ts = self.typesetting();
        let entry = self.choices.entry(cur).or_default();
        entry.missing = 0;
        entry.lines.retain(|line| self.taken.contains(line));
        for &id in &self.candidates {
            if chosen.contains(&id) == ts {
                entry.lines.insert(id);
            }
        }
        self.update_sources(session);
        if !self.sources.is_empty() && self.source.is_none_or(|s| !self.sources.contains(&s)) {
            self.source = self
                .active_source(session)
                .filter(|s| self.sources.contains(s))
                .or_else(|| self.sources.first().copied());
        }
        if let Some(root) = self.graph.clone() {
            self.edit(root, session);
        }
    }

    fn with_choice(&self, mut graph: NodeGraph, doc: &SubtitleDocument) -> NodeGraph {
        let Some(cur) = self.current else {
            return graph;
        };
        let Some(c) = self.choices.get(&cur) else {
            return graph;
        };
        graph.sources.clear();
        graph.skip.clear();
        let candidates = self.candidate_lines(doc).into_iter().map(|line| line.id);
        let mut named: BTreeSet<LineId> = candidates.chain(self.taken.iter().copied()).collect();
        named.retain(|line| c.lines.contains(line));
        let target_refs = if graph.target == GraphTarget::Lines {
            &mut graph.sources
        } else {
            &mut graph.skip
        };
        let lines = doc.lines().filter(|line| named.contains(&line.id));
        target_refs.extend(lines.map(|line| line_ref_in(doc, line)));
        graph
    }

    pub fn chosen_count(&self) -> usize {
        self.sources.len()
    }

    pub fn chosen_not_found(&self) -> usize {
        self.current
            .and_then(|id| self.choices.get(&id))
            .map_or(0, |c| c.missing)
    }

    /// How many chosen Lines have an effect or motion, so that the graph makes nothing from them.
    pub fn chosen_taken(&self) -> usize {
        let choice = self.current.and_then(|id| self.choices.get(&id));
        choice.map_or(0, |c| c.lines.intersection(&self.taken).count())
    }

    pub fn can_use_grid_selection(&self) -> bool {
        self.grid_selection
            .iter()
            .any(|id| self.candidates.contains(id) && !self.sources.contains(id))
    }

    pub fn set_chosen(&mut self, lines: &[LineId], chosen: bool, session: &DocumentSession) {
        self.change_choice(session, |set| {
            for &id in lines {
                if chosen {
                    set.insert(id);
                } else {
                    set.remove(&id);
                }
            }
        });
    }

    pub fn choose_style(&mut self, style: &str, session: &DocumentSession) {
        let wanted = style.as_bytes();
        let matching: Vec<LineId> = self
            .candidate_lines(session.document())
            .into_iter()
            .filter(|l| wanted.is_empty() || l.style == wanted)
            .map(|l| l.id)
            .collect();
        self.change_choice(session, |set| {
            set.extend(matching);
        });
    }

    pub fn clear_chosen(&mut self, session: &DocumentSession) {
        self.taken.clear();
        self.change_choice(session, BTreeSet::clear);
    }

    pub fn use_grid_selection(&mut self, session: &DocumentSession) {
        let grid = self.grid_selection.clone();
        self.change_choice(session, |set| {
            set.extend(grid);
        });
    }

    pub fn sources(&self, doc: &SubtitleDocument) -> Vec<SourceLineRow> {
        self.filtered_sources(doc, &SourcesFilter::default())
    }

    pub fn filtered_sources(
        &self,
        doc: &SubtitleDocument,
        filter: &SourcesFilter,
    ) -> Vec<SourceLineRow> {
        let cand_set: BTreeSet<LineId> = self.candidates.iter().copied().collect();
        let chosen_set: BTreeSet<LineId> = self.sources.iter().copied().collect();
        let text_q = filter.text.trim().to_ascii_lowercase();
        let mut out = Vec::with_capacity(cand_set.len());
        for (row_idx, line) in doc.lines().enumerate() {
            if !cand_set.contains(&line.id) {
                continue;
            }
            let chosen = chosen_set.contains(&line.id);
            if filter.chosen_only && !chosen {
                continue;
            }
            let style = String::from_utf8_lossy(&line.style).into_owned();
            if !filter.style.is_empty() && style != filter.style {
                continue;
            }
            let text = strip_override_blocks(&String::from_utf8_lossy(&line.text));
            if !text_q.is_empty() && !text.to_ascii_lowercase().contains(&text_q) {
                continue;
            }
            out.push(SourceLineRow {
                line: line.id,
                chosen,
                actor: String::from_utf8_lossy(&line.actor).into_owned(),
                number: row_idx + 1,
                text,
                style,
                start_ms: line.start.value.microseconds() / 1_000,
                end_ms: line.end.value.microseconds() / 1_000,
                selected: self.source_selection.contains(&line.id),
            });
        }
        out
    }

    pub fn source(&self) -> Option<LineId> {
        self.source
    }

    pub fn set_source(&mut self, id: LineId) {
        if self.source == Some(id) || !self.candidates.contains(&id) {
            return;
        }
        self.source = Some(id);
        self.schedule_preview();
    }

    pub fn source_selection(&self) -> Vec<LineId> {
        self.source_selection.iter().copied().collect()
    }

    pub fn set_source_selection(&mut self, ids: &[LineId]) {
        self.source_selection = ids
            .iter()
            .copied()
            .filter(|id| self.candidates.contains(id))
            .collect();
    }

    pub fn source_number(&self, doc: &SubtitleDocument) -> usize {
        self.source
            .and_then(|source| doc.row(source))
            .map_or(0, |row| row + 1)
    }

    pub fn source_start_ms(&self, doc: &SubtitleDocument) -> i64 {
        self.source
            .and_then(|id| doc.line(id))
            .map_or(0, |l| l.start.value.microseconds() / 1_000)
    }

    pub fn source_end_ms(&self, doc: &SubtitleDocument) -> i64 {
        self.source
            .and_then(|id| doc.line(id))
            .map_or(0, |l| l.end.value.microseconds() / 1_000)
    }

    pub fn has_lua(&self) -> bool {
        self.graph
            .as_ref()
            .and_then(|g| flatten_graph(g).ok())
            .is_some_and(|flat| flat.nodes.iter().any(is_lua_node))
    }

    pub fn lua_nodes(&self) -> Vec<String> {
        let Some(flat) = self.graph.as_ref().and_then(|g| flatten_graph(g).ok()) else {
            return Vec::new();
        };
        flat.nodes
            .iter()
            .filter(|n| is_lua_node(n))
            .map(|n| n.id.clone())
            .collect()
    }

    pub fn has_plugin_nodes(&self) -> bool {
        self.graph
            .as_ref()
            .and_then(|g| flatten_graph(g).ok())
            .is_some_and(|flat| {
                flat.nodes
                    .iter()
                    .any(|n| plugin_of_node_type(&n.node_type).is_some())
            })
    }

    pub fn draws_text(&self) -> bool {
        self.graph
            .as_ref()
            .and_then(|g| flatten_graph(g).ok())
            .is_some_and(|flat| flat.nodes.iter().any(|n| n.node_type == "drawings.text"))
    }

    fn uses_audio(&self) -> bool {
        self.graph
            .as_ref()
            .and_then(|g| flatten_graph(g).ok())
            .is_some_and(|flat| flat.nodes.iter().any(|n| n.node_type == "audio.peaks"))
    }

    fn uses_images(&self) -> bool {
        self.graph
            .as_ref()
            .and_then(|g| flatten_graph(g).ok())
            .is_some_and(|flat| flat.nodes.iter().any(|n| n.node_type == "textures.image"))
    }

    pub fn trusted(&self) -> bool {
        !self.has_lua() || (!self.pending_asks && self.lua_trusted)
    }

    /// Shares `trust` with the template editor: trusting a document in one trusts it in both.
    pub fn set_trust(&mut self, trust: SharedLuaTrust) {
        self.trust = trust;
    }

    /// Which Lua of an open `.hss` may run, here as for the Lines the file makes. It has no part in
    /// [`Self::set_trust`].
    pub fn set_hss_lua(&mut self, permission: LuaPermission) {
        self.hss_lua = permission;
    }

    /// The Lua of a `.hss` that the user wrote or allowed here since the last call.
    pub fn take_written_lua(&mut self) -> BTreeSet<LuaCodeId> {
        std::mem::take(&mut self.written_lua)
    }

    fn hss_codes(&self, session: &DocumentSession) -> Option<Arc<BTreeSet<LuaCodeId>>> {
        let binding = HssBinding::of(session.document())?;
        let of = (session.serial(), session.version());
        let mut held = self.hss_codes.borrow_mut();
        let held = match held.take() {
            Some(codes) if codes.0 == of => held.insert(codes),
            _ => held.insert((of, Arc::new(lua_codes(binding.blocks())))),
        };
        Some(Arc::clone(&held.1))
    }

    fn trusts(&self, session: &DocumentSession) -> bool {
        match self.hss_codes(session) {
            Some(codes) => codes.iter().all(|code| self.hss_lua.allows(code)),
            None => self.trust.borrow().trusts(session),
        }
    }

    fn trust_now(&mut self, session: &DocumentSession) {
        let Some(codes) = self.hss_codes(session) else {
            self.trust.borrow_mut().trust(session);
            return;
        };
        let mut allowed = match &self.hss_lua {
            LuaPermission::Allowed => return,
            LuaPermission::Only(allowed) => BTreeSet::clone(allowed),
            LuaPermission::Denied => BTreeSet::new(),
        };
        allowed.extend(codes.iter().cloned());
        self.hss_lua = LuaPermission::Only(Arc::new(allowed));
        self.written_lua.extend(codes.iter().cloned());
    }

    fn trusts_with_graph(&self, session: &DocumentSession, graph: &NodeGraph) -> bool {
        if HssBinding::of(session.document()).is_some() {
            return self.hss_lua == LuaPermission::Allowed;
        }
        self.trust.borrow().trusts_with_graph(session, graph)
    }

    fn check_trust(&mut self, session: &DocumentSession) {
        self.lua_trusted = self.trusts(session);
    }

    /// Lets the Lua that the document holds now run, with a pending edit. Lua that gets in by
    /// anything but an edit made here asks again.
    pub fn trust_document(&mut self, session: &mut DocumentSession) {
        self.commit(session);
        self.trust_now(session);
        self.trust_changed(session);
    }

    /// Runs the preview that waited for trust, wherever the user gave it.
    pub fn trust_changed(&mut self, session: &DocumentSession) {
        let was_trusted = self.lua_trusted;
        self.check_trust(session);
        if self.lua_trusted != was_trusted {
            self.schedule_preview();
        }
    }

    pub fn has_run_errors(&self) -> bool {
        self.run_failed
            || self
                .run_problems
                .iter()
                .any(|p| p.severity == ProblemSeverity::Error)
    }

    pub fn can_run(&self) -> bool {
        self.editable
            && self.graph.is_some()
            && !self.newer_format
            && self.trusted()
            && self
                .graph
                .as_ref()
                .is_some_and(|g| validate_graph(g).is_empty())
            && !self.has_run_errors()
    }

    /// Whether the file makes its graphs' Lines itself on every edit, as a `.hss` does.
    pub fn applies_itself(&self) -> bool {
        self.applies_itself
    }

    pub fn can_apply(&self) -> bool {
        !self.applies_itself
            && !self.sources.is_empty()
            && self.can_run()
            && self.applying.is_none()
    }

    pub fn can_apply_selected(&self) -> bool {
        self.can_apply() && !self.source_selection.is_empty()
    }

    pub fn preview_on_video(&self) -> bool {
        self.preview_on_video
    }

    pub fn set_preview_on_video(&mut self, on: bool) {
        self.preview_on_video = on;
        if !on {
            self.compare.reset();
        }
    }

    pub fn video_preview(&self) -> bool {
        self.shown
            && self.preview_on_video
            && self.preview.is_some()
            && self.source.is_some()
            && self.trusted()
    }

    pub fn preview_kept(&self) -> bool {
        self.preview_kept && self.trusted()
    }

    pub fn preview_ms(&self) -> f64 {
        self.preview_seconds * 1_000.0
    }

    pub fn preview_lines(&self) -> &[Line] {
        self.preview
            .as_ref()
            .filter(|_| self.trusted())
            .map_or(&[], |r| &r.lines)
    }

    pub fn preview_resolution(&self) -> Option<Resolution> {
        if !self.trusted() {
            return None;
        }
        self.preview.as_ref().and_then(|r| r.resolution)
    }

    pub fn set_script_resolution(&mut self, session: &mut DocumentSession) -> bool {
        let Some(res) = self.preview_resolution() else {
            return false;
        };
        self.commit(session);
        let cmd = hikari_document::Command::new(
            b"Setting the script resolution",
            session.revision(),
            BTreeSet::new(),
            false,
            move |doc| {
                doc.set_script_info(b"PlayResX", res.width.to_string().into_bytes());
                doc.set_script_info(b"PlayResY", res.height.to_string().into_bytes());
                true
            },
        );
        let ok = session.run(cmd).is_ok();
        if ok {
            self.seen_revision = None;
            self.refresh(session);
        }
        ok
    }

    pub fn preview_blocked(&self) -> &'static str {
        if !self.shown || !self.preview_on_video || self.graph.is_none() {
            return "";
        }
        if self.source.is_none() {
            return "noSource";
        }
        if !self.trusted() {
            return "untrusted";
        }
        if self.preview.is_none()
            && (self.has_run_errors()
                || self
                    .graph
                    .as_ref()
                    .is_some_and(|g| !validate_graph(g).is_empty()))
        {
            return "problems";
        }
        if self.sources.is_empty() {
            return "noSource";
        }
        ""
    }

    fn compare_now_ms(&self) -> i64 {
        if let Some(clock) = &self.compare_clock {
            return clock();
        }
        0
    }

    pub fn comparing_source(&self) -> bool {
        self.compare.comparing_source
    }

    pub fn set_comparing_source(&mut self, on: bool) {
        let vp = self.video_preview();
        self.compare.set_comparing(on, vp);
    }

    pub fn compare_key_pressed(&mut self, auto_repeat: bool) {
        let vp = self.video_preview();
        let now = self.compare_now_ms();
        self.compare.key_pressed(auto_repeat, vp, now);
    }

    pub fn compare_key_released(&mut self, auto_repeat: bool) {
        let vp = self.video_preview();
        let now = self.compare_now_ms();
        self.compare.key_released(auto_repeat, vp, now);
    }

    pub fn cancel_compare_hold(&mut self) {
        let vp = self.video_preview();
        self.compare.cancel_hold(vp);
    }

    pub fn video_time_changed(&mut self, ms: i64, session: &DocumentSession) {
        if !self.shown || !self.preview_on_video || self.graph.is_none() || self.sources.is_empty()
        {
            return;
        }
        let at_us = ms * 1_000;
        let found = session
            .document()
            .lines()
            .find(|l| {
                l.start.value.microseconds() <= at_us
                    && at_us < l.end.value.microseconds()
                    && self.sources.contains(&l.id)
            })
            .map(|l| l.id);
        let Some(found) = found else {
            return;
        };
        if Some(found) == self.source {
            return;
        }
        self.source = Some(found);
        self.schedule_preview();
    }

    /// What [`Self::video_document`] depends on besides the document; `None` when it shows nothing.
    pub fn video_state(&self) -> Option<(u64, Option<LineId>, bool)> {
        self.video_preview()
            .then_some((self.previews, self.source, self.compare.comparing_source))
    }

    /// Produces the preview/compare SubtitleDocument shown on the video surface. `doc` is what the video shows
    /// without it, and `own` the Document itself: a `.hss` shows a source's Lines in its place.
    pub fn video_document(
        &self,
        doc: &SubtitleDocument,
        own: &SubtitleDocument,
    ) -> Option<SubtitleDocument> {
        if !self.video_preview() {
            return None;
        }
        let source_id = self.source?;
        let preview = self.preview.as_ref()?;
        let mut out = doc.clone();

        let mut from = i64::MAX;
        let mut to = i64::MIN;
        if let Some(src_line) = own.line(source_id) {
            from = from.min(src_line.start.value.microseconds() / 1_000);
            to = to.max(src_line.end.value.microseconds() / 1_000);
        }
        for l in &preview.lines {
            from = from.min(l.start.value.microseconds() / 1_000);
            to = to.max(l.end.value.microseconds() / 1_000);
        }

        let name = preview.name.clone();
        out.remove_lines_if(|l| {
            if !is_generated_by(l, &name) {
                return false;
            }
            if l.generated_from().0 != 0 {
                return is_same_source(own, l.generated_from(), source_id);
            }
            l.start.value.microseconds() / 1_000 < to && l.end.value.microseconds() / 1_000 > from
        });

        if self.compare.comparing_source {
            if let Some(existing) = out.line(source_id) {
                let mut updated: Line = (**existing).clone();
                updated.comment = false;
                out.replace_line(SharedLine::new(updated));
            } else if let Some(source) = own.line(source_id) {
                out.append_lines(std::slice::from_ref(source));
            }
            return Some(out);
        }

        for &id in &preview.applied {
            if let Some(existing) = out.line(id) {
                let mut updated: Line = (**existing).clone();
                updated.comment = true;
                out.replace_line(SharedLine::new(updated));
            }
        }
        if let Some(res) = preview.resolution {
            out.set_script_info(b"PlayResX", res.width.to_string().into_bytes());
            out.set_script_info(b"PlayResY", res.height.to_string().into_bytes());
        }
        for fields in &preview.styles {
            out.append_style(fields.clone());
        }
        let lines: Vec<_> = preview.lines.iter().cloned().map(SharedLine::new).collect();
        out.append_lines(&lines);
        Some(out)
    }

    fn ensure_lua_port(&mut self) -> Option<Arc<dyn LuaNodeExecutor>> {
        if !((self.trusted() && self.has_lua()) || self.has_plugin_nodes()) {
            return None;
        }
        if self.lua_port_cached.is_none()
            && let Some(factory) = &self.lua_factory
        {
            self.lua_port_cached = Some(factory());
        }
        self.lua_port_cached.clone()
    }

    fn cancel_preview(&mut self) {
        self.preview_generation += 1;
        if let Some(progress) = &self.preview_running {
            progress.stop.store(true, Ordering::Relaxed);
        }
    }

    fn stop_preview(&mut self) {
        self.cancel_preview();
        self.preview_pending = false;
        self.preview_due = false;
    }

    fn schedule_preview(&mut self) {
        self.cancel_preview();
        if self.shown {
            self.preview_due = true;
            self.preview_waits += 1;
        }
    }

    /// While a preview is due: a number that changes when the wait before it starts again.
    pub fn preview_wait(&self) -> Option<u64> {
        self.preview_due.then_some(self.preview_waits)
    }

    /// The run a due preview needs, for a background thread; give its result to
    /// [`Self::finish_preview`]. While another run is still stopping, the new one follows it.
    pub fn start_preview(&mut self, session: &DocumentSession) -> Option<PreviewJob> {
        self.preview_due = false;
        if self.applying.is_some() || !self.shown {
            return None;
        }
        let (Some(g), Some(graph), Some(source)) = (
            self.current_graph().cloned(),
            self.graph.clone(),
            self.source,
        ) else {
            self.stop_preview();
            self.clear_preview();
            return None;
        };
        if self.preview_running.is_some() {
            self.cancel_preview();
            self.preview_pending = true;
            return None;
        }
        self.preview_generation += 1;
        self.preview_pending = false;
        let progress = Arc::new(NodeEffectProgress::default());
        self.preview_running = Some(Arc::clone(&progress));
        Some(PreviewJob {
            document: session.document().clone(),
            new_document: session.is_new_document(),
            name: g.name,
            style: g.style,
            graph,
            line: g.line,
            source,
            measure: self.measure.clone(),
            glyphs: self.draws_text().then(|| self.glyphs.clone()).flatten(),
            images: self.image_source(),
            lua: self.ensure_lua_port(),
            trust_lua: self.trusted(),
            audio: self.audio_port.clone(),
            video: self.video_resolution,
            cache: Arc::clone(&self.cache),
            progress,
            generation: self.preview_generation,
        })
    }

    /// Shows the result unless something changed since the run started. Returns whether another
    /// preview waited for this one to end.
    pub fn finish_preview(&mut self, result: PreviewResult) -> bool {
        self.preview_running = None;
        let stale = result.stopped
            || result.generation != self.preview_generation
            || self.applying.is_some()
            || !self.shown;
        if !stale {
            self.apply_preview_result(result.run, result.trace);
        }
        std::mem::take(&mut self.preview_pending) && self.applying.is_none() && self.shown
    }

    /// Whether the first preview since the last change of graph, file or line is still to come.
    pub fn preview_awaited(&self) -> bool {
        self.preview.is_none()
            && (self.preview_due || self.preview_pending || self.preview_running.is_some())
    }

    fn clear_preview(&mut self) {
        self.preview = None;
        self.previews += 1;
        self.trace = NodeValueTrace::default();
        self.textures.clear();
        self.run_problems.clear();
        self.run_failed = false;
        self.compare.reset();
    }

    fn apply_preview_result(&mut self, run: NodeEffectRun, mut trace: NodeValueTrace) {
        self.run_failed = !run.ran;
        self.run_problems = run.problems.clone();
        if run.ran && !self.has_run_errors() {
            let looks = std::mem::take(&mut trace.textures).into_iter();
            self.textures = looks.map(|(node, look)| (node, Arc::new(look))).collect();
            self.trace = trace;
            self.preview_seconds = run.seconds;
            self.preview = Some(run);
            self.previews += 1;
            self.preview_kept = false;
        } else {
            self.preview_kept = self.preview.is_some();
            if self.preview.is_none() {
                self.compare.reset();
            }
        }
    }

    pub fn edit(&mut self, root: NodeGraph, session: &DocumentSession) {
        if !self.editable || self.newer_format {
            return;
        }
        if !self.pending {
            self.pending_serial = Some(session.serial());
            self.pending_base = self.graph_line_text(session.document());
        }
        self.graph = Some(root);
        self.pending = true;
        self.edits += 1;
        self.check_trust(session);
        self.schedule_preview();
    }

    fn edit_view(&mut self, v: NodeGraph, session: &DocumentSession) {
        if let Some(cur) = self.graph.clone()
            && let Some(root) = with_graph_at(cur, &self.path, &v)
        {
            self.edit(root, session);
        }
    }

    fn insert_in_view(
        &mut self,
        v: NodeGraph,
        inserted: &NodeGraph,
        origin: InsertOrigin,
        session: &DocumentSession,
    ) {
        self.pending_asks |= !origin.keeps_lua_trust()
            && holds_lua(inserted)
            && !self.trusts_with_graph(session, inserted);
        self.edit_view(v, session);
        self.pending_asks &= self.pending;
    }

    fn edit_view_if_changed(&mut self, from: &NodeGraph, to: NodeGraph, session: &DocumentSession) {
        if graph_text(&to) != graph_text(from) {
            self.edit_view(to, session);
        }
    }

    pub fn commit(&mut self, session: &mut DocumentSession) {
        if !self.pending {
            return;
        }
        let overwritten = self.pending_overwritten(session);
        let asks = self.pending_asks;
        self.drop_pending();
        if overwritten {
            self.seen_revision = None;
            self.refresh(session);
            return;
        }
        let (Some(cur), Some(graph)) = (self.current, self.graph.clone()) else {
            return;
        };
        let with_ch = self.with_choice(graph, session.document());
        let trusted = !asks && self.trusts(session);
        if edit_graph(session, cur, &with_ch).is_ok() {
            if trusted {
                self.trust_now(session);
            }
            let text = self.graph_line_text(session.document());
            self.choices.entry(cur).or_default().graph_text = text;
        }
        self.seen_revision = None;
        self.refresh(session);
    }

    fn run_graph_command<F>(&mut self, session: &mut DocumentSession, cmd: F) -> bool
    where
        F: FnOnce(&mut DocumentSession) -> bool,
    {
        self.run_graph_command_from(InsertOrigin::Editor, session, cmd)
    }

    fn run_graph_command_from<F>(
        &mut self,
        origin: InsertOrigin,
        session: &mut DocumentSession,
        cmd: F,
    ) -> bool
    where
        F: FnOnce(&mut DocumentSession) -> bool,
    {
        self.commit(session);
        if !self.editable {
            return false;
        }
        let trusted = origin.keeps_lua_trust() && self.trusts(session);
        if !cmd(session) {
            return false;
        }
        if trusted {
            self.trust_now(session);
        }
        self.seen_revision = None;
        self.refresh(session);
        true
    }

    fn problem_row(&self, node: &str, port: &str, message: &str, severity: &str) -> ProblemItem {
        let mut prefix = String::new();
        for id in &self.path {
            prefix.push_str(id);
            prefix.push('/');
        }
        let view_node = if let Some(rest) = node.strip_prefix(&prefix)
            && !rest.is_empty()
        {
            rest.split('/').next().unwrap_or("").to_owned()
        } else {
            String::new()
        };
        ProblemItem {
            node: node.to_owned(),
            view_node,
            port: port.to_owned(),
            message: message.to_owned(),
            severity: severity.to_owned(),
        }
    }

    pub fn problems(&self) -> Vec<ProblemItem> {
        let Some(graph) = &self.graph else {
            return Vec::new();
        };
        let found: Vec<GraphProblem> = validate_graph(graph);
        let mut out = Vec::new();
        for p in &found {
            out.push(self.problem_row(&p.node, &p.port, &p.message, "error"));
        }
        if found.is_empty() {
            for p in &self.run_problems {
                let sev = if self.run_failed {
                    "error"
                } else {
                    match p.severity {
                        ProblemSeverity::Error => "error",
                        ProblemSeverity::Warning => "warning",
                    }
                };
                out.push(self.problem_row(&p.node, "", &p.message, sev));
            }
        }
        out
    }

    pub fn nodes(&self) -> Vec<CanvasNodeItem> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        let rank = |s: &str| match s {
            "error" => 3,
            "info" => 1,
            _ => 2,
        };
        let mut problem_severity: BTreeMap<String, String> = BTreeMap::new();
        for p in self.problems() {
            let sev = if p.severity.is_empty() {
                "warning".to_owned()
            } else {
                p.severity
            };
            let replace = problem_severity
                .get(&p.view_node)
                .is_none_or(|cur| rank(&sev) > rank(cur));
            if replace {
                problem_severity.insert(p.view_node, sev);
            }
        }

        let mut out = Vec::with_capacity(v.nodes.len());
        for n in &v.nodes {
            let spec = node_spec(&n.node_type);
            let ports = node_ports(n);
            let mut inputs = Vec::new();
            let mut outputs = Vec::new();
            if let Ok(ps) = &ports {
                for p in &ps.inputs {
                    let wired = feeding(&v, &n.id, &p.name).is_some();
                    if !wired && !reads_input(n, &p.name) {
                        continue;
                    }
                    let field = spec.as_ref().and_then(|s| field_spec(s, &p.name));
                    let has_field = field.is_some();
                    let shown = has_field && n.shown.iter().any(|s| s == &p.name);
                    let changed = has_field
                        && n.fields
                            .as_object()
                            .is_some_and(|obj| obj.contains_key(&p.name));
                    inputs.push(CanvasPortItem {
                        name: p.name.clone(),
                        port_type: port_type_name(p.port_type).to_owned(),
                        type_title_id: port_type_title_id(p.port_type),
                        wired,
                        constant: if wired || !has_field {
                            String::new()
                        } else {
                            constant_text(self.i18n.as_ref(), &node_field(n, &p.name))
                        },
                        changed,
                        fallback: if has_field {
                            let empty = new_graph_node(n.id.clone(), n.node_type.clone(), None);
                            constant_text(self.i18n.as_ref(), &node_field(&empty, &p.name))
                        } else {
                            String::new()
                        },
                        has_field,
                        shown,
                    });
                }
                for p in &ps.outputs {
                    outputs.push(CanvasPortItem {
                        name: p.name.clone(),
                        port_type: port_type_name(p.port_type).to_owned(),
                        type_title_id: port_type_title_id(p.port_type),
                        wired: feeds_out(&v, &n.id, &p.name),
                        constant: String::new(),
                        changed: false,
                        fallback: String::new(),
                        has_field: false,
                        shown: false,
                    });
                }
            } else {
                for wire in &v.wires {
                    if wire.to.node == n.id {
                        add_wired_port(&mut inputs, &wire.to.port);
                    }
                    if wire.from.node == n.id {
                        add_wired_port(&mut outputs, &wire.from.port);
                    }
                }
            }
            let mut field_rows = Vec::new();
            for f in card_fields(n) {
                let val = node_field(n, &f.name);
                let text = if n.node_type == "tags.tags"
                    && f.name == "tags"
                    && let Some(arr) = val.as_array()
                {
                    arr.iter()
                        .filter_map(|row| row.get("tag").and_then(Value::as_str))
                        .map(|t| format!("\\{t}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    let choice = (f.kind == FieldKind::Choice)
                        .then(|| val.as_str())
                        .flatten()
                        .map(|id| choice_title(&n.node_type, &f.name, id, self.i18n.as_ref()));
                    choice
                        .filter(|title| !title.is_empty())
                        .unwrap_or_else(|| constant_text(self.i18n.as_ref(), &val))
                };
                let label = field_display_name(&f.name, self.i18n.as_ref());
                field_rows.push(CanvasCardField {
                    name: f.name,
                    label,
                    kind: kind_name(f.kind).to_owned(),
                    text,
                    value: val,
                });
            }
            let mut title = node_title(&n.node_type, self.i18n.as_ref());
            if n.node_type == "tags.tag" {
                title.push_str(" \\");
                title.push_str(&constant_text(self.i18n.as_ref(), &node_field(n, "tag")));
            }
            let code = if n.node_type == "lua.code" {
                constant_text(self.i18n.as_ref(), &node_field(n, "code"))
            } else if is_lua_node(n) {
                constant_text(self.i18n.as_ref(), &node_field(n, "path_expression"))
            } else {
                String::new()
            };
            let (x, y) = n.at.unwrap_or((0.0, 0.0));
            let sev = problem_severity.get(&n.id).cloned().unwrap_or_default();
            out.push(CanvasNodeItem {
                id: n.id.clone(),
                node_type: n.node_type.clone(),
                title,
                fields: field_rows,
                code,
                known: spec.is_some(),
                group: n.node_type == "groups.group",
                lua: is_lua_node(n),
                folds: folds_unwired_outputs(n),
                x,
                y,
                problem: !sev.is_empty(),
                problem_severity: sev,
                bypass: n.bypass,
                collapsed: n.collapsed,
                inputs,
                outputs,
            });
        }
        out
    }

    pub fn wires(&self) -> Vec<CanvasWireItem> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        v.wires
            .iter()
            .map(|w| {
                let mut port_type = "Any".to_owned();
                if let Some(from) = v.nodes.iter().find(|n| n.id == w.from.node)
                    && let Ok(ps) = node_ports(from)
                    && let Some(p) = ps.outputs.iter().find(|p| p.name == w.from.port)
                {
                    port_type = port_type_name(p.port_type).to_owned();
                }
                CanvasWireItem {
                    from_node: w.from.node.clone(),
                    from_port: w.from.port.clone(),
                    to_node: w.to.node.clone(),
                    to_port: w.to.port.clone(),
                    port_type,
                    via: w.via.clone(),
                }
            })
            .collect()
    }

    pub fn frames(&self) -> Vec<CanvasFrameItem> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        v.frames
            .iter()
            .map(|f| CanvasFrameItem {
                title: f.title.clone(),
                x: f.at.0,
                y: f.at.1,
                width: f.size.0,
                height: f.size.1,
            })
            .collect()
    }

    pub fn inspector(&self, doc: &SubtitleDocument) -> Option<InspectorModel> {
        let v = self.view()?;
        let id = self.selection.first()?;
        let n = v.nodes.iter().find(|n| n.id == *id)?;
        let spec = node_spec(&n.node_type);
        let ports = node_ports(n);

        let full = self.full_id(&n.id);

        let mut outputs = Vec::new();
        let mut values = Vec::new();
        if let Ok(ps) = &ports {
            for p in &ps.outputs {
                outputs.push((p.name.clone(), port_type_name(p.port_type).to_owned()));
            }
            if let Some(traced) = self.trace.values.get(&full) {
                for p in &ps.outputs {
                    if let Some(val) = traced.get(&p.name) {
                        values.push((p.name.clone(), node_value_text(self.i18n.as_ref(), val)));
                    }
                }
            }
        }

        let warnings: Vec<ProblemItem> = self
            .problems()
            .into_iter()
            .filter(|p| p.view_node == n.id)
            .collect();

        let (emitted_lines, emitted_ms) = self
            .preview
            .as_ref()
            .filter(|_| self.path.is_empty())
            .and_then(|run| run.emits.iter().find(|e| e.node == n.id))
            .map(|e| (Some(e.lines), Some(e.seconds * 1_000.0)))
            .unwrap_or((None, None));

        let export_note = (n.node_type == "textures.image").then(|| {
            let text = |i18n: &I18n| i18n.get("node-effects-image-cannot-export").into_owned();
            match self.i18n.as_ref() {
                Some(i18n) => text(i18n),
                None => with_bundled_i18n(text),
            }
        });

        Some(InspectorModel {
            id: n.id.clone(),
            node_type: n.node_type.clone(),
            title: node_title(&n.node_type, self.i18n.as_ref()),
            summary: node_summary(&n.node_type, self.i18n.as_ref()),
            export_note,
            known: spec.is_some(),
            category: spec
                .as_ref()
                .map(|s| node_category_title(&s.category, self.i18n.as_ref()))
                .unwrap_or_default(),
            group: n.node_type == "groups.group",
            lua: is_lua_node(n),
            random: spec
                .as_ref()
                .is_some_and(|s| field_spec(s, "seed").is_some()),
            graph_seed: self.seed(),
            outputs,
            values,
            values_line: self.source_number(doc),
            warnings,
            emitted_lines,
            emitted_ms,
            texture: self.textures.get(&full).cloned(),
            texture_kept: self.preview_kept || self.has_errors(),
        })
    }

    fn full_id(&self, node: &str) -> String {
        let mut full = String::new();
        for seg in &self.path {
            full.push_str(seg);
            full.push('/');
        }
        full.push_str(node);
        full
    }

    fn has_errors(&self) -> bool {
        self.problems().iter().any(|p| p.severity == "error")
    }

    fn texture_size_text(&self, node: &GraphNode) -> Option<String> {
        let bytes = self.textures.get(&self.full_id(&node.id))?.drawing_bytes?;
        if self.has_errors() {
            return None;
        }
        let mut args = FluentArgs::new();
        args.set("count", node_field(node, "levels").as_i64()?);
        args.set("kilobytes", format!("{:.1}", bytes as f64 / 1024.0));
        let text = |i18n: &I18n| i18n.format("node-effects-texture-size", &args);
        Some(match self.i18n.as_ref() {
            Some(i18n) => text(i18n),
            None => with_bundled_i18n(text),
        })
    }

    pub fn form(&self, doc: &SubtitleDocument) -> Option<FormModel> {
        let v = self.view()?;
        let nodes: Vec<&GraphNode> = self
            .selection
            .iter()
            .filter_map(|id| v.nodes.iter().find(|n| n.id == *id))
            .collect();
        if nodes.is_empty() {
            return None;
        }
        let ids: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
        let node_type = nodes[0].node_type.clone();
        let one_type = nodes.iter().all(|n| n.node_type == node_type);
        let title = node_title(&node_type, self.i18n.as_ref());
        let Some(spec) = one_type.then(|| node_spec(&node_type)).flatten() else {
            return Some(FormModel {
                ids,
                count: nodes.len(),
                one_type,
                node_type,
                title,
                fields: Vec::new(),
                wired: Vec::new(),
            });
        };

        let style_names = self.styles(doc);
        let tag_spec = active_tag_spec(&nodes);
        let mut fields = Vec::new();
        for f in &spec.fields {
            if matches!(f.kind, FieldKind::Ports | FieldKind::Graph) {
                continue;
            }
            if nodes.len() > 1
                && (f.kind == FieldKind::List
                    || (node_type == "lua.code" && f.name == "code")
                    || (node_type == "tags.move" && f.name == "path_expression"))
            {
                continue;
            }
            if node_type == "tags.tag" {
                match &tag_spec {
                    None if f.name != "tag" && f.name != "precision" => continue,
                    Some(ts) if !tag_uses_field(ts, &f.name) => continue,
                    _ => {}
                }
            }
            if f.name != "precision" && !nodes.iter().any(|n| reads_input(n, &f.name)) {
                continue;
            }
            let mut row = self.build_field_row(&v, &nodes, f, &style_names);
            let lbl = shared_label(&nodes, &f.name);
            if lbl != row.name {
                row.label = Some(lbl);
            }
            if node_type == "math.calculate" && f.name == "op" {
                let first_op = node_field(nodes[0], "op");
                if nodes
                    .iter()
                    .all(|n| same_json(&node_field(n, "op"), &first_op))
                    && let Some(op_s) = first_op.as_str()
                {
                    let note = calculate_note(op_s, self.i18n.as_ref());
                    if !note.is_empty() {
                        row.note = Some(note);
                    }
                }
            }
            if node_type == "textures.noise" && matches!(f.name.as_str(), "roughness" | "detail") {
                row.idle = nodes.iter().all(|n| node_field(n, "octaves") == 1);
            }
            if node_type == "units.texture_levels" && f.name == "levels" && nodes.len() == 1 {
                row.note = self.texture_size_text(nodes[0]);
            }
            if node_type == "audio.peaks"
                && f.name == "smoothing"
                && !row.mixed
                && self.video_fps > 0.0
                && let Some(val) = row.value.as_ref().and_then(Value::as_f64)
            {
                let frames = (val * self.video_fps / 1_000.0).round() as i64;
                row.suffix = Some(frames_text(self.i18n.as_ref(), frames));
            }
            if node_type == "tags.move"
                && f.name == "path_expression"
                && nodes.len() == 1
                && let Some(expr) = row.value.as_ref().and_then(Value::as_str)
                && !expr.trim().is_empty()
                && let Some(err) = self.check_path_expression_syntax(expr)
            {
                row.problem = Some(err);
            }
            fields.push(row);
        }

        let mut wired = Vec::new();
        if nodes.len() == 1
            && let Ok(ps) = node_ports(nodes[0])
        {
            for p in &ps.inputs {
                if field_spec(&spec, &p.name).is_some() {
                    continue;
                }
                if node_type == "tags.tags" && p.name != "before" {
                    continue;
                }
                let feed = feeding(&v, &nodes[0].id, &p.name);
                wired.push(WiredInputRow {
                    name: p.name.clone(),
                    port_type: port_type_name(p.port_type).to_owned(),
                    from: feed
                        .as_ref()
                        .map_or_else(String::new, |e| format!("{} › {}", e.node, e.port)),
                    from_node: feed.as_ref().map(|e| e.node.clone()),
                    from_port: feed.as_ref().map(|e| e.port.clone()),
                });
            }
        }

        Some(FormModel {
            ids,
            count: nodes.len(),
            one_type,
            node_type,
            title,
            fields,
            wired,
        })
    }

    /// The field of an input that `node` shows on its card, for editing it there.
    pub fn card_field(
        &self,
        node: &str,
        input: &str,
        doc: &SubtitleDocument,
    ) -> Option<FormFieldRow> {
        let v = self.view()?;
        let node = v.nodes.iter().find(|n| n.id == node)?;
        let spec = node_spec(&node.node_type)?;
        let field = field_spec(&spec, input)?;
        Some(self.build_field_row(&v, &[node], field, &self.styles(doc)))
    }

    fn choice_items(&self, node_type: &str, field: &str, ids: &[String]) -> Vec<FormChoiceItem> {
        let i18n = self.i18n.as_ref();
        ids.iter()
            .map(|id| {
                let label = choice_title(node_type, field, id, i18n);
                FormChoiceItem {
                    id: id.clone(),
                    label: if label.is_empty() { id.clone() } else { label },
                    group: choice_group_title(node_type, field, id, i18n),
                }
            })
            .collect()
    }

    fn build_field_row(
        &self,
        graph: &NodeGraph,
        nodes: &[&GraphNode],
        f: &FieldSpec,
        style_names: &[String],
    ) -> FormFieldRow {
        let first = node_field(nodes[0], &f.name);
        let mixed = nodes
            .iter()
            .any(|n| !same_json(&node_field(n, &f.name), &first));
        let mut choices = f.choices.clone();
        let mut choice_items = self.choice_items(&nodes[0].node_type, &f.name, &f.choices);

        let (mut min, mut max) = if f.kind == FieldKind::Alpha {
            (Some(0.0), Some(255.0))
        } else {
            (f.minimum, f.maximum)
        };
        let mut kind = kind_name(f.kind).to_owned();
        let mut unit = if f.kind == FieldKind::Time {
            unit_text("ms", self.i18n.as_ref())
        } else {
            unit_text(&f.unit, self.i18n.as_ref())
        };
        let mut mono = (nodes[0].node_type == "drawings.shape" && f.name == "shape")
            || (nodes[0].node_type == "tags.tag" && matches!(f.name.as_str(), "tag" | "drawing"));

        if let Some(ts) = active_tag_spec(nodes) {
            if f.name == "value" && matches!(ts.kind, TagValueKind::Number | TagValueKind::Integer)
            {
                kind = tag_kind_name(ts.kind).to_owned();
                unit = unit_text(ts.unit, self.i18n.as_ref());
                min = ts.minimum;
                max = ts.maximum;
            } else if f.name == "text" {
                match ts.kind {
                    TagValueKind::Font => kind = "Font".to_owned(),
                    TagValueKind::Style => {
                        kind = "Style".to_owned();
                        choices = style_names.to_vec();
                        choice_items = style_names
                            .iter()
                            .map(|s| FormChoiceItem {
                                id: s.clone(),
                                label: s.clone(),
                                group: None,
                            })
                            .collect();
                    }
                    TagValueKind::Raw => mono = true,
                    _ => {}
                }
            } else if f.name == "fade" {
                kind = "Fade7".to_owned();
            }
        }

        let is_code = (nodes[0].node_type == "lua.code" && f.name == "code")
            || (nodes[0].node_type == "tags.move" && f.name == "path_expression");
        let changed = nodes.iter().any(|n| {
            n.fields.get(&f.name).is_some_and(|v| {
                !v.is_null() && (f.fallback.is_null() || !same_json(v, &f.fallback))
            })
        });
        let summary = node_field_summary(&nodes[0].node_type, &f.name, self.i18n.as_ref());
        let placeholder = if nodes[0].node_type == "tags.move" && f.name == "path" {
            Some(summary.clone())
        } else if nodes[0].node_type == "tags.move" && f.name == "path_expression" {
            Some(words(self.i18n.as_ref(), "node-effects-lua-e-g-u-x", &[]))
        } else {
            None
        };

        let mut tag_rows = Vec::new();
        let mut styles_out = Vec::new();
        if nodes[0].node_type == "tags.tags" && f.name == "tags" {
            kind = "TagList".to_owned();
            choices = node_tag_names();
            choice_items = self.choice_items("tags.tag", "tag", &choices);
            styles_out = style_names.to_vec();
            if !mixed && let Some(arr) = first.as_array() {
                for entry in arr {
                    let Some(obj) = entry.as_object() else {
                        continue;
                    };
                    let tag_name = obj.get("tag").and_then(Value::as_str).unwrap_or("an");
                    let meta = node_tag_spec(tag_name)
                        .map(|spec| meta_for_tag(spec, self.i18n.as_ref()))
                        .unwrap_or(TagFieldMeta {
                            tag: tag_name.to_owned(),
                            kind: "Number".to_owned(),
                            value: Value::Null,
                            unit: String::new(),
                            minimum: None,
                            maximum: None,
                            range: String::new(),
                            mono: false,
                            port_type: "Number".to_owned(),
                        });
                    let value = obj
                        .get("value")
                        .cloned()
                        .unwrap_or_else(|| meta.value.clone());
                    let as_input = obj.get("input").and_then(Value::as_bool).unwrap_or(false);
                    let feed = (nodes.len() == 1 && as_input)
                        .then(|| feeding(graph, &nodes[0].id, tag_name))
                        .flatten();
                    tag_rows.push(FormTagRow {
                        meta,
                        value,
                        input: as_input,
                        from: feed
                            .as_ref()
                            .map_or_else(String::new, |e| format!("{} › {}", e.node, e.port)),
                        from_node: feed.as_ref().map(|e| e.node.clone()),
                        from_port: feed.as_ref().map(|e| e.port.clone()),
                    });
                }
            }
        }

        let feed = (nodes.len() == 1)
            .then(|| feeding(graph, &nodes[0].id, &f.name))
            .flatten();
        let value = match (mixed, f.kind) {
            (false, _) => Some(first),
            (true, FieldKind::Point) => Some(shared_point(nodes, &f.name)),
            (true, _) => None,
        };

        FormFieldRow {
            name: f.name.clone(),
            label: None,
            kind,
            value,
            mixed,
            choices,
            choice_items,
            minimum: min,
            maximum: max,
            range: range_text(min, max, self.i18n.as_ref()),
            unit,
            suffix: None,
            mono,
            code: is_code,
            changed,
            summary,
            note: None,
            placeholder,
            problem: None,
            from: feed
                .as_ref()
                .map_or_else(String::new, |e| format!("{} › {}", e.node, e.port)),
            from_node: feed.as_ref().map(|e| e.node.clone()),
            from_port: feed.as_ref().map(|e| e.port.clone()),
            port_type: String::new(),
            tag_rows,
            styles: styles_out,
            control: field_control(&nodes[0].node_type, &f.name),
            idle: false,
        }
    }

    pub fn field_refusal(&self, field: &str, value: &Value) -> Option<String> {
        let v = self.view()?;
        let nodes: Vec<&GraphNode> = self
            .selection
            .iter()
            .filter_map(|id| v.nodes.iter().find(|n| n.id == *id))
            .collect();
        nodes
            .iter()
            .find_map(|n| field_refusal(&nodes, field, &with_own_slots(n, field, value)))
            .map(|refusal| refusal.text(self.i18n.as_ref()))
    }

    pub fn node_field_refusal(&self, node_id: &str, field: &str, value: &Value) -> Option<String> {
        let v = self.view()?;
        let node = v.nodes.iter().find(|n| n.id == node_id)?;
        field_refusal(&[node], field, value).map(|refusal| refusal.text(self.i18n.as_ref()))
    }

    pub fn tag_field_meta(&self, tag: &str) -> Option<TagFieldMeta> {
        tag_field_meta(tag, self.i18n.as_ref())
    }

    pub fn node_name_refusal(&self, from: &str, to: &str) -> Option<String> {
        node_name_refusal(self.view().as_ref(), from, to)
            .map(|refusal| refusal.text(self.i18n.as_ref()))
    }

    pub(crate) fn selected_field_values(&self, field: &str) -> Vec<(String, Option<Value>)> {
        let nodes = self.view().map(|v| v.nodes).unwrap_or_default();
        self.selection
            .iter()
            .filter_map(|id| nodes.iter().find(|n| n.id == *id))
            .map(|n| (n.id.clone(), n.fields.get(field).cloned()))
            .collect()
    }

    pub(crate) fn restore_field_values(
        &mut self,
        field: &str,
        values: &[(String, Option<Value>)],
        session: &DocumentSession,
    ) {
        let Some(v) = self.view() else {
            return;
        };
        let restored = values.iter().fold(v.clone(), |graph, (node, value)| {
            with_field_on_nodes(graph, std::slice::from_ref(node), field, value.as_ref())
        });
        self.edit_view_if_changed(&v, restored, session);
    }

    pub fn set_selected_field(
        &mut self,
        field: &str,
        value: &Value,
        session: &DocumentSession,
    ) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let nodes: Vec<&GraphNode> = self
            .selection
            .iter()
            .filter_map(|id| v.nodes.iter().find(|n| n.id == *id))
            .collect();
        let Some(first) = nodes.first() else {
            return false;
        };
        if !nodes.iter().all(|n| n.node_type == first.node_type) {
            return false;
        }
        let Some(spec) = node_spec(&first.node_type) else {
            return false;
        };
        let Some(f) = field_spec(&spec, field) else {
            return false;
        };
        let own_values = nodes.iter().map(|n| with_own_slots(n, field, value));
        let mut written: Vec<Value> = Vec::with_capacity(nodes.len());
        for value in own_values {
            if field_refusal(&nodes, field, &value).is_some() {
                return false;
            }
            let mut j = field_json(Some(f), &value);
            if let Some(ts) = active_tag_spec(&nodes)
                && f.name == "value"
                && ts.kind == TagValueKind::Integer
                && let Some(d) = j.as_f64()
            {
                j = Value::from(d.round() as i64);
            }
            written.push(j);
        }
        if nodes
            .iter()
            .zip(&written)
            .all(|(n, j)| n.fields.get(&f.name) == Some(j))
        {
            return true;
        }
        let ids: Vec<String> = nodes.iter().map(|n| n.id.clone()).collect();
        let first_type = first.node_type.clone();
        let field_key = f.name.clone();
        let mut next = ids.iter().zip(&written).fold(v, |graph, (id, j)| {
            with_field_on_nodes(graph, std::slice::from_ref(id), &field_key, Some(j))
        });
        if first_type == "tags.tags" && field_key == "tags" {
            for id in &ids {
                if let Some(node) = next.nodes.iter().find(|n| n.id == *id)
                    && let Ok(ps) = node_ports(node)
                {
                    next.wires.retain(|w| {
                        w.to.node != *id || ps.inputs.iter().any(|p| p.name == w.to.port)
                    });
                }
            }
        }
        self.edit_view(next, session);
        true
    }

    pub fn reset_selected_field(&mut self, field: &str, session: &DocumentSession) {
        let Some(v) = self.view() else {
            return;
        };
        let ids: Vec<String> = self
            .selection
            .iter()
            .filter_map(|id| v.nodes.iter().find(|n| n.id == *id))
            .map(|n| n.id.clone())
            .collect();
        let any_set = ids.iter().any(|id| {
            v.nodes
                .iter()
                .find(|n| &n.id == id)
                .is_some_and(|n| n.fields.as_object().is_some_and(|o| o.contains_key(field)))
        });
        if ids.is_empty() || !any_set {
            return;
        }
        let next = with_field_on_nodes(v, &ids, field, None);
        self.edit_view(next, session);
    }

    pub fn picking_point(&self) -> &str {
        &self.picking_point
    }

    pub fn pick_point(&mut self, field: &str) {
        let ok = self.editable
            && self.view().is_some_and(|v| {
                let nodes: Vec<&GraphNode> = self
                    .selection
                    .iter()
                    .filter_map(|id| v.nodes.iter().find(|n| n.id == *id))
                    .collect();
                nodes.first().is_some_and(|first| {
                    nodes.iter().all(|n| n.node_type == first.node_type)
                        && node_spec(&first.node_type)
                            .and_then(|s| field_spec(&s, field).cloned())
                            .is_some_and(|f| f.kind == FieldKind::Point)
                })
            });
        self.picking_point = if ok { field.to_owned() } else { String::new() };
    }

    pub fn point_picked(&mut self, x: f64, y: f64, session: &mut DocumentSession) -> bool {
        let field = std::mem::take(&mut self.picking_point);
        if field.is_empty() {
            return false;
        }
        let val = serde_json::json!([x, y]);
        if !self.set_selected_field(&field, &val, session) {
            return false;
        }
        self.commit(session);
        true
    }

    pub fn cancel_pick(&mut self) {
        self.picking_point.clear();
    }

    pub fn add_node(
        &mut self,
        node_type: &str,
        x: f64,
        y: f64,
        from_node: Option<&str>,
        from_port: Option<&str>,
        session: &DocumentSession,
    ) -> Option<String> {
        let mut v = self.view()?;
        node_spec(node_type)?;
        let id = free_node_id(&v, node_type);
        let node = new_graph_node(id.clone(), node_type.to_owned(), Some((x, y)));
        v.nodes.push(node.clone());
        if let (Some(fn_id), Some(fp)) = (from_node, from_port)
            && !fn_id.is_empty()
            && let Ok(ps) = node_ports(&node)
        {
            for p in &ps.inputs {
                let wire = GraphWire {
                    from: GraphEnd {
                        node: fn_id.to_owned(),
                        port: fp.to_owned(),
                    },
                    to: GraphEnd {
                        node: id.clone(),
                        port: p.name.clone(),
                    },
                    via: Vec::new(),
                };
                if wire_refusal(&v, &wire).is_none() {
                    v = with_wire(v, wire);
                    break;
                }
            }
        }
        self.edit_view(v, session);
        self.add_recent(node_type);
        self.selection = vec![id.clone()];
        Some(id)
    }

    pub fn move_node(&mut self, node_id: &str, x: f64, y: f64, session: &DocumentSession) {
        let Some(mut v) = self.view() else {
            return;
        };
        if let Some(n) = v.nodes.iter_mut().find(|n| n.id == node_id) {
            if n.at == Some((x, y)) {
                return;
            }
            n.at = Some((x, y));
            self.edit_view(v, session);
        }
    }

    pub fn move_nodes(&mut self, ids: &[String], dx: f64, dy: f64, session: &DocumentSession) {
        let Some(v) = self.view() else {
            return;
        };
        if ids.is_empty() || (dx == 0.0 && dy == 0.0) {
            return;
        }
        let next = with_nodes_moved(v, ids, dx, dy);
        self.edit_view(next, session);
    }

    pub fn remove_node(&mut self, node_id: &str, session: &DocumentSession) {
        let Some(v) = self.view() else {
            return;
        };
        if !v.nodes.iter().any(|n| n.id == node_id) {
            return;
        }
        let next = without_node(v, node_id);
        self.edit_view(next, session);
        self.selection.retain(|id| id != node_id);
    }

    pub fn remove_selected(&mut self, session: &mut DocumentSession) {
        let Some(mut v) = self.view() else {
            return;
        };
        if self.selection.is_empty() {
            return;
        }
        let count = self.selection.len();
        for id in &self.selection {
            v = without_node(v, id);
        }
        self.selection.clear();
        self.edit_view(v, session);
        self.commit(session);
        self.last_confirmation = Some(Confirmation::DeletedNodes(count));
    }

    pub fn wire_problem(
        &self,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
    ) -> Option<WireProblem> {
        let Some(v) = self.view() else {
            return Some(WireProblem::NoGraph);
        };
        let wire = GraphWire {
            from: GraphEnd {
                node: from_node.to_owned(),
                port: from_port.to_owned(),
            },
            to: GraphEnd {
                node: to_node.to_owned(),
                port: to_port.to_owned(),
            },
            via: Vec::new(),
        };
        let refused = wire_refusal(&v, &wire)?;
        let problem = match refused.reason {
            WireRefusal::Types => WireProblem::Types {
                from: refused.from,
                to: refused.to,
            },
            WireRefusal::Loop => WireProblem::Loop,
            WireRefusal::SameNode => WireProblem::SameNode,
            WireRefusal::UnknownNode | WireRefusal::NotAnOutput | WireRefusal::NotAnInput => {
                WireProblem::UnknownPort
            }
        };
        Some(problem)
    }

    pub fn connect_ports(
        &mut self,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
        session: &DocumentSession,
    ) -> Option<WireProblem> {
        if let Some(problem) = self.wire_problem(from_node, from_port, to_node, to_port) {
            return Some(problem);
        }
        let v = self.view()?;
        let wire = GraphWire {
            from: GraphEnd {
                node: from_node.to_owned(),
                port: from_port.to_owned(),
            },
            to: GraphEnd {
                node: to_node.to_owned(),
                port: to_port.to_owned(),
            },
            via: Vec::new(),
        };
        self.edit_view(with_wire(v, wire), session);
        None
    }

    pub fn disconnect_input(&mut self, node: &str, port: &str, session: &DocumentSession) {
        let Some(mut v) = self.view() else {
            return;
        };
        let before = v.wires.len();
        v.wires
            .retain(|w| !(w.to.node == node && w.to.port == port));
        if v.wires.len() != before {
            self.edit_view(v, session);
        }
    }

    pub fn disconnect_output(&mut self, node: &str, port: &str, session: &DocumentSession) {
        let Some(mut v) = self.view() else {
            return;
        };
        let before = v.wires.len();
        v.wires
            .retain(|w| !(w.from.node == node && w.from.port == port));
        if v.wires.len() != before {
            self.edit_view(v, session);
        }
    }

    pub fn disconnect_all(&mut self, node: &str, session: &DocumentSession) {
        let Some(v) = self.view() else {
            return;
        };
        let before = v.wires.len();
        let loose = with_node_disconnected(v, node);
        if loose.wires.len() != before {
            self.edit_view(loose, session);
        }
    }

    pub fn place_node_on_wire(
        &mut self,
        node_id: &str,
        from: (&str, &str),
        to: (&str, &str),
        session: &DocumentSession,
    ) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let wire = GraphWire {
            from: GraphEnd {
                node: from.0.to_owned(),
                port: from.1.to_owned(),
            },
            to: GraphEnd {
                node: to.0.to_owned(),
                port: to.1.to_owned(),
            },
            via: Vec::new(),
        };
        let Some(put) = with_node_on_wire(v, node_id, &wire) else {
            return false;
        };
        self.edit_view(put, session);
        true
    }

    pub fn catalogue_entries(&self) -> Vec<CatalogueEntry> {
        let ports = |list: &[PortSpec]| -> Vec<(String, String)> {
            list.iter()
                .map(|p| (p.name.clone(), port_type_name(p.port_type).to_owned()))
                .collect()
        };
        let mut specs: Vec<(NodeSpec, String)> = node_catalogue()
            .iter()
            .map(|spec| (spec.clone(), String::new()))
            .collect();
        for plugin in plugin_nodes() {
            specs.push((plugin.spec, plugin.plugin_name));
        }
        specs
            .into_iter()
            .map(|(spec, plugin)| CatalogueEntry {
                node_type: spec.id.clone(),
                category: spec.category.clone(),
                category_title: node_category_title(&spec.category, self.i18n.as_ref()),
                title: node_title(&spec.id, self.i18n.as_ref()),
                summary: node_summary(&spec.id, self.i18n.as_ref()),
                inputs: ports(&spec.inputs),
                outputs: ports(&spec.outputs),
                inside_groups: matches!(spec.id.as_str(), "groups.input" | "groups.output"),
                lua: spec.id == "lua.code",
                plugin,
            })
            .collect()
    }

    pub fn check_path_expression_syntax(&self, expr: &str) -> Option<String> {
        let factory = self.lua_factory.as_ref()?;
        let port = factory();
        let call = NodeCall {
            node: "path_expression".to_owned(),
            code: format!("return {expr}"),
            inputs: Vec::new(),
            outputs: vec![NodePortSpec {
                name: "x".to_owned(),
                port_type: NodePortType::Number,
            }],
            rows: Vec::new(),
        };
        match port.run(&call) {
            Ok(_) => None,
            Err(failure) => {
                let msg = if let Some(rest) = failure.message.strip_prefix("code:") {
                    format!("Path expression:{rest}")
                } else {
                    format!("Path expression: {}", failure.message)
                };
                Some(msg)
            }
        }
    }

    pub fn insert_node_on_wire(
        &mut self,
        node_type: &str,
        at: (f64, f64),
        from: (&str, &str),
        to: (&str, &str),
        session: &DocumentSession,
    ) -> Option<String> {
        let mut v = self.view()?;
        node_spec(node_type)?;
        let id = free_node_id(&v, node_type);
        v.nodes
            .push(new_graph_node(id.clone(), node_type.to_owned(), Some(at)));
        let wire = GraphWire {
            from: GraphEnd {
                node: from.0.to_owned(),
                port: from.1.to_owned(),
            },
            to: GraphEnd {
                node: to.0.to_owned(),
                port: to.1.to_owned(),
            },
            via: Vec::new(),
        };
        let put = with_node_on_wire(v, &id, &wire)?;
        self.edit_view(put, session);
        self.add_recent(node_type);
        self.selection = vec![id.clone()];
        Some(id)
    }

    pub fn put_node_on_wire(
        &mut self,
        node_id: &str,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
        session: &DocumentSession,
    ) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let wire = GraphWire {
            from: GraphEnd {
                node: from_node.to_owned(),
                port: from_port.to_owned(),
            },
            to: GraphEnd {
                node: to_node.to_owned(),
                port: to_port.to_owned(),
            },
            via: Vec::new(),
        };
        let Some(put) = with_node_on_wire(v, node_id, &wire) else {
            return false;
        };
        self.edit_view(put, session);
        true
    }

    pub fn fits_on_wire(
        &self,
        node_id: &str,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
    ) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let wire = GraphWire {
            from: GraphEnd {
                node: from_node.to_owned(),
                port: from_port.to_owned(),
            },
            to: GraphEnd {
                node: to_node.to_owned(),
                port: to_port.to_owned(),
            },
            via: Vec::new(),
        };
        with_node_on_wire(v, node_id, &wire).is_some()
    }

    pub fn connect_choices(&self, node: &str, port: &str, input: bool) -> Vec<ConnectChoice> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for n in &v.nodes {
            if n.id == node {
                continue;
            }
            let Ok(ps) = node_ports(n) else {
                continue;
            };
            let candidates: &[PortSpec] = if input { &ps.outputs } else { &ps.inputs };
            for p in candidates {
                let wire = if input {
                    GraphWire {
                        from: GraphEnd {
                            node: n.id.clone(),
                            port: p.name.clone(),
                        },
                        to: GraphEnd {
                            node: node.to_owned(),
                            port: port.to_owned(),
                        },
                        via: Vec::new(),
                    }
                } else {
                    GraphWire {
                        from: GraphEnd {
                            node: node.to_owned(),
                            port: port.to_owned(),
                        },
                        to: GraphEnd {
                            node: n.id.clone(),
                            port: p.name.clone(),
                        },
                        via: Vec::new(),
                    }
                };
                if wire_refusal(&v, &wire).is_none() {
                    out.push(ConnectChoice {
                        node: n.id.clone(),
                        port: p.name.clone(),
                        title: node_title(&n.node_type, self.i18n.as_ref()),
                        port_type: port_type_name(p.port_type).to_owned(),
                    });
                }
            }
        }
        out
    }

    pub fn reset_field(&mut self, node: &str, field: &str, session: &DocumentSession) {
        let Some(v) = self.view() else {
            return;
        };
        let has_field = v.nodes.iter().any(|n| {
            n.id == node
                && n.fields
                    .as_object()
                    .is_some_and(|obj| obj.contains_key(field))
        });
        if !has_field {
            return;
        }
        let next = with_field_on_nodes(v, &[node.to_owned()], field, None);
        self.edit_view(next, session);
    }

    pub fn set_field(&mut self, node: &str, field: &str, value: &Value, session: &DocumentSession) {
        let Some(mut v) = self.view() else {
            return;
        };
        if let Some(n) = v.nodes.iter_mut().find(|n| n.id == node) {
            let spec = node_spec(&n.node_type);
            let f = spec.as_ref().and_then(|s| field_spec(s, field));
            let mut j = field_json(f, value);
            if n.node_type == "textures.image"
                && field == "file"
                && let Some(raw) = j.as_str()
            {
                let (raw_rel, raw_hash) = parse_image_file_field(raw);
                let rel = raw_rel.replace('\\', "/");
                let normalized = if runs_its_own_graphs(session.document()) {
                    if !rel.is_empty()
                        && let Some(port) = self.image_source()
                        && let Ok(bytes) = port.load_image(&rel)
                    {
                        format_image_file_hss(&rel, &hash_image_bytes(&bytes))
                    } else {
                        let prev_rel = n
                            .fields
                            .get("file")
                            .and_then(Value::as_str)
                            .map(|s| strip_image_file_hash(s).replace('\\', "/"));
                        match raw_hash {
                            Some(sha) if prev_rel.as_deref() == Some(rel.as_str()) => {
                                format_image_file_hss(&rel, sha)
                            }
                            _ => rel,
                        }
                    }
                } else {
                    rel
                };
                j = Value::String(normalized);
            }
            if n.fields.get(field) == Some(&j) {
                return;
            }
            if !n.fields.is_object() {
                n.fields = Value::Object(Map::new());
            }
            if let Some(obj) = n.fields.as_object_mut() {
                obj.insert(field.to_owned(), j);
            }
            self.edit_view(v, session);
        }
    }

    pub fn rename_node(&mut self, from: &str, to: &str, session: &DocumentSession) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let Some(renamed) = with_node_renamed(v, from, to) else {
            return false;
        };
        self.edit_view(renamed, session);
        for id in &mut self.selection {
            if id == from {
                *id = to.to_owned();
            }
        }
        true
    }

    pub fn group_selection(&mut self, session: &DocumentSession) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        if self.selection.is_empty() {
            return false;
        }
        let group_id = free_node_id(&v, "groups.group");
        let Some(grouped) = grouped_nodes(&v, &self.selection, &group_id) else {
            return false;
        };
        self.edit_view(grouped, session);
        self.selection = vec![group_id];
        true
    }

    pub fn enter_group(&mut self, node: &str) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        let Some(n) = v.nodes.iter().find(|n| n.id == node) else {
            return false;
        };
        if n.node_type != "groups.group" {
            return false;
        }
        self.path.push(n.id.clone());
        if self.view().is_none() {
            self.path.pop();
            return false;
        }
        self.selection.clear();
        true
    }

    pub fn leave_group(&mut self) -> bool {
        let Some(group) = self.path.pop() else {
            return false;
        };
        self.selection = vec![group];
        true
    }

    pub fn can_paste(&self) -> bool {
        parse_graph(&self.clipboard_text).is_ok_and(|g| !g.nodes.is_empty())
    }

    pub fn copy_selection(&mut self) -> bool {
        let Some(v) = self.view() else {
            return false;
        };
        if self.selection.is_empty() {
            return false;
        }
        let clip = copied_nodes(&v, &self.selection);
        self.clipboard_text = graph_text(&clip);
        self.trusted_copy = self.trusted().then(|| self.clipboard_text.clone());
        true
    }

    pub fn cut_selection(&mut self, session: &mut DocumentSession) -> bool {
        if !self.copy_selection() {
            return false;
        }
        self.remove_selected(session);
        true
    }

    pub fn paste(&mut self, x: f64, y: f64, session: &DocumentSession) -> Vec<String> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        let Ok(clip) = parse_graph(&self.clipboard_text) else {
            return Vec::new();
        };
        if clip.nodes.is_empty() {
            return Vec::new();
        }
        let origin = if self.trusted_copy.as_ref() == Some(&self.clipboard_text) {
            InsertOrigin::Editor
        } else {
            InsertOrigin::Clipboard
        };
        let pasted = with_pasted(v, &clip, (x, y));
        self.insert_in_view(pasted.graph, &clip, origin, session);
        self.selection = pasted.ids.clone();
        pasted.ids
    }

    pub fn duplicate_selection(&mut self, session: &DocumentSession) -> Vec<String> {
        let Some(v) = self.view() else {
            return Vec::new();
        };
        if self.selection.is_empty() {
            return Vec::new();
        }
        let clip = copied_nodes(&v, &self.selection);
        if clip.nodes.is_empty() {
            return Vec::new();
        }
        let left = clip
            .nodes
            .iter()
            .filter_map(|n| n.at.map(|p| p.0))
            .fold(f64::INFINITY, f64::min);
        let top = clip
            .nodes
            .iter()
            .filter_map(|n| n.at.map(|p| p.1))
            .fold(f64::INFINITY, f64::min);
        let pasted = with_pasted(v, &clip, (left + 20.0, top + 20.0));
        self.edit_view(pasted.graph, session);
        self.selection = pasted.ids.clone();
        pasted.ids
    }

    pub fn set_bypassed(&mut self, ids: &[String], bypass: bool, session: &DocumentSession) {
        if let Some(v) = self.view()
            && !ids.is_empty()
        {
            let next = with_nodes_bypassed(v.clone(), ids, bypass);
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn set_collapsed(&mut self, ids: &[String], collapsed: bool, session: &DocumentSession) {
        if let Some(v) = self.view()
            && !ids.is_empty()
        {
            let next = with_nodes_collapsed(v.clone(), ids, collapsed);
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn set_input_shown(
        &mut self,
        node: &str,
        input: &str,
        shown: bool,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view() {
            let next = with_input_shown(v.clone(), node, input, shown);
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn add_frame(
        &mut self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        title: &str,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view()
            && width > 0.0
            && height > 0.0
        {
            let next = with_frame(
                v,
                GraphFrame {
                    title: title.to_owned(),
                    at: (x, y),
                    size: (width, height),
                },
            );
            self.edit_view(next, session);
        }
    }

    pub fn move_frame(&mut self, frame: usize, dx: f64, dy: f64, session: &DocumentSession) {
        if let Some(v) = self.view()
            && (dx != 0.0 || dy != 0.0)
        {
            let next = with_frame_moved(v.clone(), frame, dx, dy);
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn reshape_frame(
        &mut self,
        frame: usize,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view()
            && width > 0.0
            && height > 0.0
        {
            let next = with_frame_reshaped(v.clone(), frame, (x, y), (width, height));
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn rename_frame(&mut self, frame: usize, title: &str, session: &DocumentSession) {
        if let Some(v) = self.view() {
            let next = with_frame_renamed(v.clone(), frame, title.trim());
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn delete_frame(&mut self, frame: usize, session: &DocumentSession) {
        if let Some(v) = self.view() {
            let next = without_frame(v.clone(), frame);
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn nodes_in_frame(&self, frame: usize) -> Vec<String> {
        self.view()
            .map(|v| nodes_in_frame(&laid_out_graph(v), frame))
            .unwrap_or_default()
    }

    pub fn add_reroute(
        &mut self,
        to_node: &str,
        to_port: &str,
        index: usize,
        x: f64,
        y: f64,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view() {
            let next = with_reroute(
                v.clone(),
                &GraphEnd {
                    node: to_node.to_owned(),
                    port: to_port.to_owned(),
                },
                index,
                (x, y),
            );
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn move_reroute(
        &mut self,
        to_node: &str,
        to_port: &str,
        index: usize,
        x: f64,
        y: f64,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view() {
            let next = with_reroute_moved(
                v.clone(),
                &GraphEnd {
                    node: to_node.to_owned(),
                    port: to_port.to_owned(),
                },
                index,
                (x, y),
            );
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn delete_reroute(
        &mut self,
        to_node: &str,
        to_port: &str,
        index: usize,
        session: &DocumentSession,
    ) {
        if let Some(v) = self.view() {
            let next = without_reroute(
                v.clone(),
                &GraphEnd {
                    node: to_node.to_owned(),
                    port: to_port.to_owned(),
                },
                index,
            );
            self.edit_view_if_changed(&v, next, session);
        }
    }

    pub fn node_types_taking(&self, port_type: &str) -> Vec<String> {
        let Some(from) = port_type_named(port_type) else {
            return Vec::new();
        };
        let mut specs = node_catalogue().to_vec();
        for p in plugin_nodes() {
            specs.push(p.spec);
        }
        specs
            .into_iter()
            .filter(|s| {
                s.inputs
                    .iter()
                    .any(|p| port_types_connect(from, p.port_type))
            })
            .map(|s| s.id)
            .collect()
    }

    pub fn inputs_taking(&self, port_type: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Some(from) = port_type_named(port_type) else {
            return out;
        };
        let mut specs = node_catalogue().to_vec();
        for p in plugin_nodes() {
            specs.push(p.spec);
        }
        for s in specs {
            if let Some(inp) = s
                .inputs
                .iter()
                .find(|p| port_types_connect(from, p.port_type))
            {
                out.insert(s.id, inp.name.clone());
            }
        }
        out
    }

    pub fn outputs_feeding(&self, to_node: &str, to_port: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let Some(v) = self.view() else {
            return out;
        };
        let Some(node) = v.nodes.iter().find(|n| n.id == to_node) else {
            return out;
        };
        let Ok(ps) = node_ports(node) else {
            return out;
        };
        let Some(input) = ps.inputs.iter().find(|p| p.name == to_port) else {
            return out;
        };
        let mut specs = node_catalogue().to_vec();
        for p in plugin_nodes() {
            specs.push(p.spec);
        }
        for s in specs {
            if let Some(o) = s
                .outputs
                .iter()
                .find(|p| port_types_connect(p.port_type, input.port_type))
            {
                out.insert(s.id, o.name.clone());
            }
        }
        out
    }

    pub fn node_guide_url(&self, node_type: &str) -> String {
        let anchor = node_type.replace('.', "-");
        format!(
            "{}#node-{anchor}",
            guide_url(GuideSurface::Panel, "NodeGraph")
        )
    }

    pub fn open_node_guide(&self, node_type: &str) -> bool {
        let url = self.node_guide_url(node_type);
        self.url_opener.as_ref().is_some_and(|open| open(&url))
    }

    pub fn open_trust_guide(&self) -> bool {
        let url = format!("{}#lua-trust", guide_url(GuideSurface::Panel, "NodeGraph"));
        self.url_opener.as_ref().is_some_and(|open| open(&url))
    }

    pub fn set_seed(&mut self, seed: i64, session: &DocumentSession) {
        if let Some(mut root) = self.graph.clone()
            && root.seed != seed
        {
            root.seed = seed;
            self.edit(root, session);
        }
    }

    pub fn new_seed(&mut self, session: &DocumentSession) {
        let mut random = [0; 4];
        if getrandom::fill(&mut random).is_ok() {
            let seed = i64::from(u32::from_le_bytes(random) % 999_999) + 1;
            self.set_seed(seed, session);
        }
    }

    pub fn set_all_styles(&mut self, all: bool, session: &DocumentSession) {
        if let Some(mut root) = self.graph.clone()
            && root.all_styles != all
        {
            root.all_styles = all;
            self.edit(root, session);
            self.update_sources(session);
        }
    }

    pub fn set_style(&mut self, style: &str, session: &mut DocumentSession) {
        let Some(cur) = self.current else {
            return;
        };
        if style == self.style() {
            return;
        }
        self.run_graph_command(session, |s| set_graph_style(s, cur, style).is_ok());
    }

    pub fn new_graph(&mut self, session: &mut DocumentSession) -> bool {
        let mut graph = NodeGraph::default();
        graph.nodes.push(new_graph_node(
            "syl".to_owned(),
            "units.for_each".to_owned(),
            None,
        ));
        graph.nodes.push(new_graph_node(
            "emit".to_owned(),
            "output.emit".to_owned(),
            None,
        ));
        graph.wires.push(GraphWire {
            from: GraphEnd {
                node: "syl".to_owned(),
                port: "units".to_owned(),
            },
            to: GraphEnd {
                node: "emit".to_owned(),
                port: "units".to_owned(),
            },
            via: Vec::new(),
        });
        let laid = laid_out_graph(graph);
        let name = free_graph_name(
            session.document(),
            &words(self.i18n.as_ref(), "node-effects-new-graph", &[]),
        );
        let style = default_style(session.document(), self.source);
        let mut added = None;
        let ok = self.run_graph_command(session, |s| {
            if let Ok(line) = add_graph(s, &name, &style, &laid, None) {
                added = Some(line);
                true
            } else {
                false
            }
        });
        if ok && let Some(id) = added {
            self.set_current(id, session);
        }
        ok
    }

    pub fn presets() -> Vec<(usize, &'static str, &'static str)> {
        node_graph_presets()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let key = if !p.example.is_empty() {
                    p.example
                } else {
                    p.template_file
                };
                PRESET_TEXT_IDS
                    .iter()
                    .find(|(k, _, _)| *k == key)
                    .map(|(_, title_id, desc_id)| (i, *title_id, *desc_id))
            })
            .collect()
    }

    pub fn typesetting_presets() -> Vec<(usize, &'static str, &'static str)> {
        typesetting_graphs()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                TYPESETTING_TEXT_IDS
                    .iter()
                    .find(|(k, _, _)| *k == p.id)
                    .map(|(_, title_id, desc_id)| (i, *title_id, *desc_id))
            })
            .collect()
    }

    pub fn add_preset(&mut self, index: usize, title: &str, session: &mut DocumentSession) -> bool {
        let all = node_graph_presets();
        let Some(preset) = all.get(index) else {
            return false;
        };
        let Ok(graph) = parse_graph(preset.graph) else {
            return false;
        };
        self.insert_graph(graph, title, InsertOrigin::Shipped, session)
    }

    pub fn add_typesetting_graph(
        &mut self,
        index: usize,
        title: &str,
        session: &mut DocumentSession,
    ) -> bool {
        let all = typesetting_graphs();
        let Some(preset) = all.get(index) else {
            return false;
        };
        let Ok(graph) = parse_graph(preset.graph) else {
            return false;
        };
        let name = free_graph_name(session.document(), title);
        let source = self.sources.first().copied().or(self.source);
        let style = self.style_of_new(&graph, source, session.document());
        let mut laid = laid_out_graph(graph);
        self.name_targets(&mut laid, session.document());
        let mut added = None;
        let ok = self.run_graph_command_from(InsertOrigin::Shipped, session, |s| {
            if let Ok(line) = add_graph(s, &name, &style, &laid, None) {
                added = Some(line);
                true
            } else {
                false
            }
        });
        if ok && let Some(id) = added {
            self.set_current(id, session);
        }
        ok
    }

    fn target_lines<'a>(&self, doc: &'a SubtitleDocument) -> impl Iterator<Item = &'a Line> {
        doc.lines()
            .filter(|line| self.targets.contains(&line.id) && is_typesetting_source(line))
            .map(|line| &**line)
    }

    fn name_targets(&self, graph: &mut NodeGraph, doc: &SubtitleDocument) {
        let lines = self.target_lines(doc);
        graph
            .sources
            .extend(lines.map(|line| line_ref_in(doc, line)));
    }

    fn style_of_new(
        &self,
        graph: &NodeGraph,
        source: Option<LineId>,
        doc: &SubtitleDocument,
    ) -> String {
        let is_for_lines = self.applies_itself && graph.target == GraphTarget::Lines;
        let chosen = self.target_lines(doc).next().filter(|_| is_for_lines);
        default_style(doc, chosen.map(|line| line.id).or(source))
    }

    fn library_folder_of(&self, tier: &str) -> Option<&Path> {
        match tier {
            "project" => self.project_folder.as_deref(),
            "user" => self.library_folder.as_deref(),
            _ => None,
        }
    }

    pub fn library(&self) -> Vec<LibraryTier> {
        let mut out = Vec::new();
        if let Some(proj) = &self.project_folder {
            out.push(LibraryTier {
                tier: "project".to_owned(),
                graphs: NodeGraphLibrary::new(proj.clone()).names(),
            });
        }
        let user_graphs = self
            .library_folder
            .as_ref()
            .map(|p| NodeGraphLibrary::new(p.clone()).names())
            .unwrap_or_default();
        out.push(LibraryTier {
            tier: "user".to_owned(),
            graphs: user_graphs,
        });
        out
    }

    pub fn plugin_library(&self) -> Vec<PluginGraphGroup> {
        let mut out: Vec<PluginGraphGroup> = Vec::new();
        for g in &self.plugin_graphs {
            if let Some(last) = out.last_mut()
                && last.name == g.plugin_name
            {
                last.graphs.push(PluginGraphEntry {
                    title: g.title.clone(),
                    file: g.file.clone(),
                });
            } else {
                out.push(PluginGraphGroup {
                    name: g.plugin_name.clone(),
                    graphs: vec![PluginGraphEntry {
                        title: g.title.clone(),
                        file: g.file.clone(),
                    }],
                });
            }
        }
        out
    }

    pub fn snippets(&self) -> Vec<SnippetItem> {
        let mut out = Vec::new();
        for tier in ["project", "user"] {
            if let Some(folder) = self.library_folder_of(tier) {
                for name in NodeGraphLibrary::new(folder.to_path_buf()).names() {
                    out.push(SnippetItem {
                        tier: tier.to_owned(),
                        name,
                        title: None,
                        plugin: None,
                    });
                }
            }
        }
        for g in &self.plugin_graphs {
            out.push(SnippetItem {
                tier: "plugin".to_owned(),
                name: g.file.display().to_string(),
                title: Some(g.title.clone()),
                plugin: Some(g.plugin_name.clone()),
            });
        }
        out
    }

    pub fn library_holds(&self, tier: &str, name: &str) -> bool {
        self.library_folder_of(tier)
            .is_some_and(|f| NodeGraphLibrary::new(f.to_path_buf()).contains(name))
    }

    pub fn save_to_library(&mut self, tier: &str, session: &mut DocumentSession) -> bool {
        self.commit(session);
        let (Some(g), Some(mut graph), Some(folder)) = (
            self.current_graph().cloned(),
            self.graph.clone(),
            self.library_folder_of(tier).map(Path::to_path_buf),
        ) else {
            return false;
        };
        for line in graph.sources.iter_mut().chain(&mut graph.skip) {
            line.id = None;
        }
        let lua_asks = tier == "user" && !self.trusted();
        let saved = NodeGraphLibrary::new(folder).save(&g.name, &graph, lua_asks);
        self.last_confirmation = Some(if saved {
            Confirmation::SavedToLibrary {
                project: tier == "project",
            }
        } else {
            Confirmation::NotSavedToLibrary { name: g.name }
        });
        saved
    }

    pub fn library_name_problem(&self, tier: &str, from: &str, to: &str) -> Option<NameProblem> {
        if !is_graph_name(to) {
            return Some(NameProblem::Invalid);
        }
        if !to.eq_ignore_ascii_case(from) && self.library_holds(tier, to) {
            return Some(NameProblem::TakenInLibrary);
        }
        None
    }

    pub fn rename_in_library(&self, tier: &str, from: &str, to: &str) -> bool {
        let Some(folder) = self.library_folder_of(tier) else {
            return false;
        };
        if self.library_name_problem(tier, from, to).is_some() {
            return false;
        }
        NodeGraphLibrary::new(folder.to_path_buf()).rename(from, to)
    }

    pub fn remove_from_library(&self, tier: &str, name: &str) -> bool {
        let Some(folder) = self.library_folder_of(tier) else {
            return false;
        };
        NodeGraphLibrary::new(folder.to_path_buf()).remove(name)
    }

    pub fn move_in_library(&self, tier: &str, name: &str) -> bool {
        let other = if tier == "project" { "user" } else { "project" };
        let (Some(from), Some(to)) = (self.library_folder_of(tier), self.library_folder_of(other))
        else {
            return false;
        };
        NodeGraphLibrary::new(from.to_path_buf()).move_to(
            name,
            &NodeGraphLibrary::new(to.to_path_buf()),
            tier == "project",
        )
    }

    fn snippet_graph(&self, tier: &str, name: &str) -> Option<(NodeGraph, InsertOrigin)> {
        if tier != "plugin" {
            let library = NodeGraphLibrary::new(self.library_folder_of(tier)?.to_path_buf());
            let origin = if tier == "user" {
                InsertOrigin::OwnLibrary {
                    lua_approved: !library.lua_asks(name),
                }
            } else {
                InsertOrigin::ProjectLibrary
            };
            return Some((library.load(name).ok()?, origin));
        }
        let target = PathBuf::from(name);
        let entry = self.plugin_graphs.iter().find(|g| g.file == target)?;
        Some((read_plugin_graph(&entry.file)?, InsertOrigin::Plugin))
    }

    pub fn snippet_node_count(&self, tier: &str, name: &str) -> usize {
        self.snippet_graph(tier, name)
            .map_or(0, |(g, _)| g.nodes.len())
    }

    pub fn add_snippet(
        &mut self,
        tier: &str,
        name: &str,
        x: f64,
        y: f64,
        session: &DocumentSession,
    ) -> Option<String> {
        let v = self.view()?;
        let (snippet, origin) = self.snippet_graph(tier, name)?;
        let title = if tier == "plugin" {
            self.plugin_graphs
                .iter()
                .find(|g| g.file.as_os_str() == name)
                .map_or(name, |g| g.title.as_str())
        } else {
            name
        };
        let base = title.replace(' ', "_");
        let id = free_node_id(&v, &base);
        let added = with_snippet(v, &snippet, &id, (x, y))?;
        self.insert_in_view(added, &snippet, origin, session);
        self.selection = vec![id.clone()];
        Some(id)
    }

    pub fn add_from_library(
        &mut self,
        tier: &str,
        name: &str,
        session: &mut DocumentSession,
    ) -> bool {
        let Some((graph, origin)) = self.snippet_graph(tier, name) else {
            return false;
        };
        self.insert_graph(graph, name, origin, session)
    }

    pub fn add_from_plugin(&mut self, file: &Path, session: &mut DocumentSession) -> bool {
        let Some(entry) = self.plugin_graphs.iter().find(|g| g.file == file).cloned() else {
            return false;
        };
        let Some(graph) = read_plugin_graph(&entry.file) else {
            return false;
        };
        self.insert_graph(graph, &entry.title, InsertOrigin::Plugin, session)
    }

    fn insert_graph(
        &mut self,
        graph: NodeGraph,
        title: &str,
        origin: InsertOrigin,
        session: &mut DocumentSession,
    ) -> bool {
        let name = free_graph_name(session.document(), title);
        let style = self.style_of_new(&graph, self.source, session.document());
        let mut laid = laid_out_graph(graph);
        if self.applies_itself && laid.target == GraphTarget::Lines {
            self.name_targets(&mut laid, session.document());
        }
        let mut added = None;
        let ok = self.run_graph_command_from(origin, session, |s| {
            if let Ok(line) = add_graph(s, &name, &style, &laid, None) {
                added = Some(line);
                true
            } else {
                false
            }
        });
        if ok && let Some(id) = added {
            self.set_current(id, session);
        }
        ok
    }

    pub fn graph_name_problem(&self, name: &str) -> Option<NameProblem> {
        if !is_graph_name(name) {
            return Some(NameProblem::Invalid);
        }
        if self
            .graphs
            .iter()
            .any(|g| g.name == name && Some(g.line) != self.current)
        {
            return Some(NameProblem::TakenInFile);
        }
        None
    }

    pub fn rename_graph(&mut self, name: &str, session: &mut DocumentSession) -> bool {
        let Some(cur) = self.current else {
            return false;
        };
        if self.graph_name_problem(name).is_some() {
            return false;
        }
        self.run_graph_command(session, |s| rename_graph(s, cur, name).is_ok())
    }

    pub fn duplicate_graph(&mut self, session: &mut DocumentSession) -> bool {
        self.commit(session);
        let (Some(g), Some(graph)) = (self.current_graph().cloned(), self.graph.clone()) else {
            return false;
        };
        let name = free_graph_name(
            session.document(),
            &words(self.i18n.as_ref(), "node-effects-copy-dbdb9455", &[&g.name]),
        );
        let mut added = None;
        let ok = self.run_graph_command(session, |s| {
            if let Ok(line) = add_graph(s, &name, &g.style, &graph, Some("Duplicate graph")) {
                added = Some(line);
                true
            } else {
                false
            }
        });
        if ok && let Some(id) = added {
            self.set_current(id, session);
        }
        ok
    }

    pub fn delete_graph(&mut self, session: &mut DocumentSession) -> bool {
        let Some(cur) = self.current else {
            return false;
        };
        let name = self.name();
        let gen_count = session
            .document()
            .lines()
            .filter(|l| is_generated_by(l, &name))
            .count();
        self.drop_pending();
        if !self.run_graph_command(session, |s| delete_graph(s, cur).is_ok()) {
            return false;
        }
        self.dismiss_export_notice();
        self.last_confirmation = Some(Confirmation::DeletedGraph {
            name,
            lines: gen_count,
        });
        true
    }

    pub fn export_karaok(&self) -> bool {
        self.settings
            .as_ref()
            .is_none_or(|s| s.text(EXPORT_FORMAT_KEY) != "stock")
    }

    pub fn export_notice(&self) -> Option<usize> {
        self.export_notice
    }

    pub fn dismiss_export_notice(&mut self) {
        self.export_notice = None;
    }

    pub fn export_as_template(
        &mut self,
        karaok: bool,
        session: &mut DocumentSession,
    ) -> ExportResult {
        let Some(cur) = self.current else {
            return ExportResult {
                blockers: Vec::new(),
                exported: None,
            };
        };
        if let Some(settings) = &mut self.settings {
            let target = if karaok { "karaOK" } else { "stock" };
            let _ = settings.set(EXPORT_FORMAT_KEY, target);
        }
        let format = if karaok {
            TemplateFormat::KaraOK
        } else {
            TemplateFormat::Stock
        };
        let trust = self.trusted();
        let mut blockers = Vec::new();
        let mut exported = None;
        self.run_graph_command(session, |s| {
            match export_template_lines_session(s, cur, format, trust) {
                Ok(res) => {
                    exported = Some(res);
                    true
                }
                Err(errs) => {
                    blockers = errs;
                    false
                }
            }
        });
        self.export_notice = match &exported {
            Some(res) if res.has_build => Some(res.lines),
            _ => None,
        };
        let blocker_items = blockers
            .iter()
            .map(|p| self.problem_row(&p.node, "", &p.message, "error"))
            .collect();
        ExportResult {
            blockers: blocker_items,
            exported,
        }
    }

    pub fn last_apply(&self) -> Option<&LastApplySummary> {
        self.last_apply.as_ref()
    }

    pub fn applying(&self) -> Option<ApplyProgress> {
        self.applying.as_ref().map(|job| ApplyProgress {
            done: job.run_progress.done.load(Ordering::Relaxed),
            total: job.run_progress.total.load(Ordering::Relaxed),
        })
    }

    pub fn stop_applying(&mut self) {
        if let Some(job) = &self.applying {
            job.run_progress.stop.store(true, Ordering::Relaxed);
            job.owners_progress.stop.store(true, Ordering::Relaxed);
        }
    }

    pub fn apply(&mut self, selected_only: bool, session: &mut DocumentSession) -> bool {
        self.commit(session);
        if !(if selected_only {
            self.can_apply_selected()
        } else {
            self.can_apply()
        }) {
            return false;
        }
        let lines = if selected_only {
            self.source_selection.clone()
        } else {
            self.sources.iter().copied().collect()
        };
        self.start_apply(lines, session)
    }

    pub fn apply_to_every(&mut self, session: &mut DocumentSession) -> bool {
        self.commit(session);
        if self.typesetting() || !self.can_run() {
            return false;
        }
        let all: BTreeSet<LineId> = self.candidates.iter().copied().collect();
        self.start_apply(all, session)
    }

    pub fn apply_at(&mut self, ms: i64, session: &mut DocumentSession) -> bool {
        self.commit(session);
        if !self.can_run() {
            return false;
        }
        let at_us = ms * 1_000;
        let mut chosen_line: Option<LineId> = None;
        for l in self.candidate_lines(session.document()) {
            if l.start.value.microseconds() <= at_us && at_us < l.end.value.microseconds() {
                let is_better = chosen_line.is_none_or(|prev| {
                    self.sources.contains(&l.id) && !self.sources.contains(&prev)
                });
                if is_better {
                    chosen_line = Some(l.id);
                }
            }
        }
        let Some(id) = chosen_line else {
            return false;
        };
        let mut set = BTreeSet::new();
        set.insert(id);
        self.start_apply(set, session)
    }

    pub fn apply_again(&mut self, session: &mut DocumentSession) -> bool {
        self.commit(session);
        if !self
            .last_apply
            .as_ref()
            .is_some_and(|a| a.changed_meanwhile)
            || !self.can_run()
        {
            return false;
        }
        let lines = std::mem::take(&mut self.dropped_apply);
        self.start_apply(lines, session)
    }

    fn start_apply(&mut self, lines: BTreeSet<LineId>, session: &DocumentSession) -> bool {
        let (Some(g), Some(graph)) = (self.current_graph().cloned(), self.graph.clone()) else {
            return false;
        };
        if lines.is_empty() || self.applying.is_some() || self.applies_itself {
            return false;
        }
        self.stop_preview();
        let run_progress = Arc::new(NodeEffectProgress::default());
        let owners_progress = Arc::new(NodeEffectProgress::default());
        let rp = Arc::clone(&run_progress);
        let op = Arc::clone(&owners_progress);
        let result_slot = Arc::new(Mutex::new(None));
        let res_clone = Arc::clone(&result_slot);
        let doc = session.document().clone();
        let new_doc = session.is_new_document();
        let trust_lua = self.trusted();
        let video = self.video_resolution;
        let cache = Arc::clone(&self.cache);
        let measure = self.measure.clone();
        let glyphs = if self.draws_text() {
            self.glyphs.clone()
        } else {
            None
        };
        let images = self.image_source();
        let lua_arc = self.ensure_lua_port();
        let audio_port = self.audio_port.clone();
        let typesetting = self.typesetting();
        let every_line = !typesetting && lines.len() == self.candidates.len();
        let lines_bg = lines.clone();

        let handle = thread::spawn(move || {
            let make_audio = || {
                audio_port.as_ref().map(|(port, identity)| AudioPeaksInput {
                    port: port.as_ref(),
                    identity: identity.clone(),
                })
            };
            let owners = if !typesetting && !every_line {
                let opts = NodeEffectOptions {
                    measure: measure.as_deref(),
                    lua: lua_arc.as_deref(),
                    audio: make_audio(),
                    glyphs: glyphs.as_deref(),
                    images: images.as_deref(),
                    video,
                    trust_lua,
                    new_document: new_doc,
                    threads: 0,
                    cache: Some(cache.as_ref()),
                    progress: Some(op.as_ref()),
                    ..NodeEffectOptions::default()
                };
                Some(run_node_effect(&doc, &g.name, &g.style, &graph, opts))
            } else {
                None
            };
            let opts = NodeEffectOptions {
                measure: measure.as_deref(),
                lua: lua_arc.as_deref(),
                audio: make_audio(),
                glyphs: glyphs.as_deref(),
                images: images.as_deref(),
                video,
                sources: (!every_line).then_some(lines_bg),
                trust_lua,
                new_document: new_doc,
                threads: 0,
                cache: Some(cache.as_ref()),
                progress: Some(rp.as_ref()),
                ..NodeEffectOptions::default()
            };
            let run = run_node_effect(&doc, &g.name, &g.style, &graph, opts);
            if let Ok(mut guard) = res_clone.lock() {
                *guard = Some((run, owners));
            }
        });

        self.applying = Some(BackgroundApplyJob {
            run_progress,
            owners_progress,
            session_serial: session.serial(),
            revision: session.revision(),
            lines,
            result: result_slot,
            handle: Some(handle),
        });
        true
    }

    pub fn poll_apply(&mut self, session: &mut DocumentSession) -> bool {
        let ready = self
            .applying
            .as_ref()
            .is_some_and(|j| j.result.lock().is_ok_and(|g| g.is_some()));
        if !ready {
            return false;
        }
        self.finish_apply_blocking(session);
        true
    }

    /// Joins the active background apply thread and commits its result if the document is unchanged.
    pub fn finish_apply_blocking(&mut self, session: &mut DocumentSession) {
        let Some(mut job) = self.applying.take() else {
            return;
        };
        if let Some(h) = job.handle.take() {
            let _ = h.join();
        }
        let stopped = job.run_progress.stop.load(Ordering::Relaxed)
            || job.owners_progress.stop.load(Ordering::Relaxed);
        let outcome = job.result.lock().ok().and_then(|mut g| g.take());
        let mut edited = false;
        if stopped || session.serial() != job.session_serial {
            self.last_apply = None;
        } else if session.revision() != job.revision {
            self.last_apply = Some(LastApplySummary {
                failed: true,
                changed_meanwhile: true,
                ..LastApplySummary::default()
            });
            self.dropped_apply = job.lines;
        } else if let Some((run, owners)) = outcome {
            if !run.ran || run_has_errors(&run) {
                self.last_apply = Some(LastApplySummary {
                    failed: true,
                    ..LastApplySummary::default()
                });
            } else {
                let trusted = self.trusts(session);
                edited = apply_node_effect_session(session, &run, owners.as_ref()).is_ok();
                if edited && trusted {
                    self.trust_now(session);
                }
            }
            if edited {
                self.last_apply = Some(LastApplySummary {
                    lines: run.lines.len(),
                    sources: run.applied.len(),
                    ms: run.seconds * 1_000.0,
                    failed: false,
                    changed_meanwhile: false,
                });
            }
        }
        if edited {
            self.seen_revision = None;
            self.refresh(session);
        } else {
            self.schedule_preview();
        }
    }
}

fn feeding(graph: &NodeGraph, node: &str, port: &str) -> Option<GraphEnd> {
    graph
        .wires
        .iter()
        .find(|w| w.to.node == node && w.to.port == port)
        .map(|w| w.from.clone())
}

fn feeds_out(graph: &NodeGraph, node: &str, port: &str) -> bool {
    graph
        .wires
        .iter()
        .any(|w| w.from.node == node && w.from.port == port)
}

fn same_json(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        x == y
    } else {
        a == b
    }
}

fn shared_point(nodes: &[&GraphNode], field: &str) -> Value {
    let mut shared = point_slots(&node_field(nodes[0], field));
    for node in &nodes[1..] {
        for (slot, own) in shared.iter_mut().zip(point_slots(&node_field(node, field))) {
            if !same_json(slot, &own) {
                *slot = Value::Null;
            }
        }
    }
    Value::Array(shared.to_vec())
}

fn shared_label(nodes: &[&GraphNode], field: &str) -> String {
    let first = input_label(nodes[0], field);
    if nodes.iter().all(|n| input_label(n, field) == first) {
        first.to_owned()
    } else {
        field.to_owned()
    }
}

fn tag_uses_field(spec: &hikari_node_effects::TagSpec, name: &str) -> bool {
    if name == "tag" || name == "precision" {
        return true;
    }
    match spec.kind {
        TagValueKind::Number | TagValueKind::Integer => name == "value",
        TagValueKind::Alpha => name == "alpha",
        TagValueKind::Colour => name == "colour",
        TagValueKind::Point => name == "point",
        TagValueKind::Clip => matches!(name, "point" | "point2" | "drawing"),
        TagValueKind::Font | TagValueKind::Style | TagValueKind::Raw => name == "text",
        TagValueKind::Fade7 => name == "fade",
    }
}

const MAX_PLUGIN_GRAPH_BYTES: u64 = 4 * 1024 * 1024;

fn read_plugin_graph(path: &Path) -> Option<NodeGraph> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PLUGIN_GRAPH_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if (bytes.len() as u64) > MAX_PLUGIN_GRAPH_BYTES {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    parse_graph(&text).ok()
}

pub fn port_type_title_id(pt: PortType) -> &'static str {
    match pt {
        PortType::Number => "node-effects-number",
        PortType::Text => "node-effects-text-a933a209",
        PortType::Colour => "node-effects-colour",
        PortType::Alpha => "node-effects-alpha-47ae0306",
        PortType::Time => "node-effects-time-64d916b3",
        PortType::Point => "node-effects-point",
        PortType::Tags => "node-effects-tags",
        PortType::Drawing => "node-effects-drawing",
        PortType::Bool => "node-effects-yes-or-no",
        PortType::Units => "node-effects-units",
        PortType::Any => "node-effects-value-e1c81c0d",
        PortType::Texture => "node-effects-texture",
    }
}

fn add_wired_port(ports: &mut Vec<CanvasPortItem>, name: &str) {
    if ports.iter().any(|port| port.name == name) {
        return;
    }
    ports.push(CanvasPortItem {
        name: name.to_owned(),
        port_type: port_type_name(PortType::Any).to_owned(),
        type_title_id: port_type_title_id(PortType::Any),
        wired: true,
        constant: String::new(),
        changed: false,
        fallback: String::new(),
        has_field: false,
        shown: false,
    });
}

fn frames_text(i18n: Option<&I18n>, frames: i64) -> String {
    let mut args = FluentArgs::new();
    args.set("count", frames);
    match i18n {
        Some(i18n) => i18n.format("node-effects-frame-s", &args),
        None => with_bundled_i18n(|i18n| i18n.format("node-effects-frame-s", &args)),
    }
}

fn yes_or_no(i18n: Option<&I18n>, yes: bool) -> String {
    let id = if yes {
        "node-effects-yes"
    } else {
        "node-effects-no"
    };
    words(i18n, id, &[])
}

fn constant_text(i18n: Option<&I18n>, j: &Value) -> String {
    if let Some(d) = j.as_f64() {
        return format_number(d);
    }
    if let Some(b) = j.as_bool() {
        return yes_or_no(i18n, b);
    }
    if let Some(s) = j.as_str() {
        return s.to_owned();
    }
    if let Some(arr) = j.as_array() {
        let parts: Vec<String> = arr.iter().map(|part| constant_text(i18n, part)).collect();
        return format!("({})", parts.join(", "));
    }
    String::new()
}

fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

fn node_value_text(i18n: Option<&I18n>, v: &NodeValue) -> String {
    match v {
        NodeValue::Number(d) => format_number(*d),
        NodeValue::Bool(b) => yes_or_no(i18n, *b),
        NodeValue::Text(s) => s.clone(),
        NodeValue::Colour(c) => format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        NodeValue::Point(p) => format!("({}, {})", format_number(p.x), format_number(p.y)),
        NodeValue::Tags(t) => t.text.clone(),
        NodeValue::Drawing(d) => d.commands.clone(),
    }
}

fn strip_override_blocks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((shown, block)) = rest.split_once('{') {
        let Some((_, after)) = block.split_once('}') else {
            break;
        };
        out.push_str(shown);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn default_style(doc: &SubtitleDocument, source: Option<LineId>) -> String {
    for l in doc.lines() {
        if source == Some(l.id)
            || (source.is_none() && l.text.windows(2).any(|w| w == b"\\k" || w == b"\\K"))
        {
            return String::from_utf8_lossy(&l.style).into_owned();
        }
    }
    for section in &doc.parts().sections {
        if section.kind == SectionKind::Styles {
            for rec in section.records.iter() {
                if let Record::Style(st) = rec {
                    return String::from_utf8_lossy(&st.name).into_owned();
                }
            }
        }
    }
    "Default".to_owned()
}

#[cfg(test)]
mod tests {
    use hikari_ass::{SaveOptions, encode_ass, load_ass};
    use hikari_seams::{NoopLuaNodeExecutor, TextExtents, TextMeasureStyle};
    use serde_json::json;

    use super::*;

    fn runs_lua(c: &mut NodeEffectsController) -> bool {
        assert!(c.has_lua());
        c.ensure_lua_port().is_some()
    }

    #[test]
    fn lua_trust_covers_one_document_and_only_the_code_seen_or_written_here() {
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_lua_factory(Some(Box::new(|| Arc::new(NoopLuaNodeExecutor))));
        let mut mine = DocumentSession::new_empty_ass();
        c.refresh(&mine);
        assert!(c.new_graph(&mut mine));
        let lua = c
            .add_node("lua.code", 0.0, 0.0, None, None, &mine)
            .expect("adds");
        c.commit(&mut mine);
        assert!(!runs_lua(&mut c));

        c.trust_document(&mut mine);
        c.set_field(&lua, "code", &Value::from("return 1"), &mine);
        c.commit(&mut mine);
        assert!(runs_lua(&mut c));

        let entry = document_graphs(mine.document()).remove(0);
        let graph = entry.graph.expect("readable");
        let mut other = DocumentSession::new_empty_ass();
        add_graph(&mut other, "copy", "Default", &graph, None).expect("adds");
        c.refresh(&other);
        assert!(!runs_lua(&mut c));

        let mut changed = graph.clone();
        let node = changed
            .nodes
            .iter_mut()
            .find(|n| n.id == lua)
            .expect("kept");
        node.fields["code"] = Value::from("os.remove('x')");
        edit_graph(&mut mine, entry.line, &changed).expect("edits");
        c.refresh(&mine);
        assert!(!runs_lua(&mut c));
        assert!(c.rename_graph("renamed", &mut mine));
        assert!(!runs_lua(&mut c));

        edit_graph(&mut mine, entry.line, &graph).expect("edits");
        c.refresh(&mine);
        assert!(runs_lua(&mut c));
    }

    fn lua_graph(code: &str) -> NodeGraph {
        parse_graph(
            &json!({
                "format": 1,
                "nodes": [{ "id": "lua", "type": "lua.code", "fields": { "code": code } }],
                "wires": [],
            })
            .to_string(),
        )
        .expect("reads")
    }

    fn trusted_document() -> (NodeEffectsController, DocumentSession) {
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_lua_factory(Some(Box::new(|| Arc::new(NoopLuaNodeExecutor))));
        let mut doc = DocumentSession::new_empty_ass();
        c.refresh(&doc);
        assert!(c.insert_graph(lua_graph("a = 1"), "mine", InsertOrigin::Editor, &mut doc));
        assert!(!runs_lua(&mut c));
        c.trust_document(&mut doc);
        assert!(runs_lua(&mut c));
        (c, doc)
    }

    struct SquareLetters;

    impl TextMeasurePort for SquareLetters {
        fn measure(&self, _: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: 10.0 * text.len() as f64,
                height: 10.0,
                ..TextExtents::default()
            })
        }
    }

    #[test]
    fn applying_a_graph_keeps_the_trust_of_its_file() {
        let mut doc = DocumentSession::from_loaded(load_ass(
            b"[V4+ Styles]\n\
              Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
              Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
              [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,code once,x = 1\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
        ));
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_measure(Some(Arc::new(SquareLetters)));
        c.refresh(&doc);
        assert!(c.new_graph(&mut doc));
        c.trust_document(&mut doc);

        assert!(c.apply(false, &mut doc));
        c.finish_apply_blocking(&mut doc);
        assert!(doc.document().lines().any(|l| l.effect == b"karaoke"));
        assert!(c.trust.borrow().trusts(&doc));
    }

    #[test]
    fn lua_written_here_may_make_the_lines_of_its_hss_and_lua_from_outside_asks() {
        let file = b"HikariSub Source 1\nseed: a2b3c4d5\n\n\
            [style Romaji]\nfont: 60 Arial\n\n\
            [karaoke p7d4n2ce] 0:01 0:02\nstyle: Romaji\n~ 0 ki\n";
        let mut doc = DocumentSession::from_loaded(hikari_hss_session::open_hss(file, None));
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_lua_factory(Some(Box::new(|| Arc::new(NoopLuaNodeExecutor))));
        c.refresh(&doc);
        assert!(c.insert_graph(lua_graph("a = 1"), "mine", InsertOrigin::Plugin, &mut doc));
        assert!(!runs_lua(&mut c) && c.take_written_lua().is_empty());

        let codes = |doc: &DocumentSession| {
            lua_codes(HssBinding::of(doc.document()).expect("a .hss").blocks())
        };
        c.set_hss_lua(LuaPermission::Only(Arc::new(codes(&doc))));
        c.trust_changed(&doc);
        assert!(runs_lua(&mut c), "the user said yes to it in the bar");
        c.set_field("lua", "code", &Value::from("a = 2"), &doc);
        c.commit(&mut doc);
        assert!(runs_lua(&mut c));
        assert_eq!(c.take_written_lua(), codes(&doc));

        let entry = document_graphs(doc.document()).remove(0);
        edit_graph(&mut doc, entry.line, &lua_graph("os.exit()")).expect("edits");
        c.refresh(&doc);
        assert!(!runs_lua(&mut c) && c.take_written_lua().is_empty());
    }

    #[test]
    fn a_hss_file_gets_the_graph_and_never_its_lines() {
        let file = b"HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n\
            [style Romaji]\nfont: 60 Arial\n\n\
            [karaoke p7d4n2ce] 0:01 0:02\nstyle: Romaji\n~ 0 ki\n~ 50 ra\n";
        let opened = hikari_hss_session::open_hss(file, None);
        let mut doc = DocumentSession::from_loaded(opened);
        let lines = doc.document().lines().count();
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_measure(Some(Arc::new(SquareLetters)));
        c.set_shown(true, Some(&mut doc));
        c.refresh(&doc);
        assert!(c.new_graph(&mut doc));
        assert_eq!(document_graphs(doc.document()).len(), 1);

        let job = c.start_preview(&doc).expect("it previews");
        c.finish_preview(job.run());
        assert!(c.preview.as_ref().is_some_and(|run| !run.lines.is_empty()));

        let own = doc.document().clone();
        let source = c.source.expect("the karaoke Line");
        let mut shown = own.clone();
        shown.remove_lines_if(|line| line.id == source);
        shown.append_lines(&[SharedLine::new(
            Line {
                effect: format!("fx {}", c.name()).into_bytes(),
                text: b"made before the edit".to_vec(),
                ..Line::default()
            }
            .with_generated_from(source),
        )]);
        let picture = c.video_document(&shown, &own).expect("it previews");
        let previewed = c.preview.as_ref().map(|run| run.lines.len());
        assert_eq!(Some(picture.lines().count()), previewed);
        assert!(
            picture
                .lines()
                .all(|line| line.text != b"made before the edit")
        );

        assert!(!c.can_apply() && !c.apply(false, &mut doc) && !c.apply_to_every(&mut doc));
        assert_eq!(doc.document().lines().count(), lines);
    }

    #[test]
    fn an_edit_keeps_the_chosen_line_that_an_effect_makes_lines_from() {
        let graph = r#"{"format":1,"target":"lines","sources":[{"id":"k3m5x2qa"},{"id":"p7d4n2ce"}],"nodes":[],"wires":[]}"#;
        let file = format!(
            "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Sign]\nfont: 60 Arial\n\n\
             [graph h3m6k2qa] Glow\nstyle: Sign\nbody:\n  {graph}\n\n\
             [effect e2a3b4c5] frames\nsource: k3m5x2qa\n\n\
             @k3m5x2qa 0:01 0:02\nstyle: Sign\n> Bakery\n\n@p7d4n2ce 0:01 0:02\nstyle: Sign\n> Florist\n"
        );
        let opened = hikari_hss_session::open_hss(file.as_bytes(), None);
        let mut doc = DocumentSession::from_loaded(opened);
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.refresh(&doc);
        let counts =
            |c: &NodeEffectsController| (c.chosen_count(), c.chosen_taken(), c.chosen_not_found());
        assert_eq!(counts(&c), (1, 1, 0));

        let named = |doc: &DocumentSession| {
            let graph = document_graphs(doc.document()).remove(0).graph;
            graph.expect("it reads").sources.len()
        };
        c.set_seed(5, &doc);
        c.commit(&mut doc);
        assert_eq!((named(&doc), counts(&c)), (2, (1, 1, 0)));
        c.clear_chosen(&doc);
        c.commit(&mut doc);
        assert_eq!((named(&doc), counts(&c)), (0, (0, 0, 0)));
    }

    #[test]
    fn a_new_graph_of_chosen_lines_gets_their_style() {
        let file = "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Romaji]\nfont: 60 Arial\n\n\
             [style Sign, top]\nfont: 60 Arial\n\n\
             [karaoke r7d4n2ce] 0:01 0:02\nstyle: Romaji\n~ 0 sa\n\n\
             @p7d4n2ce 0:01 0:02\nstyle: Sign, top\n> Florist\n";
        let opened = hikari_hss_session::open_hss(file.as_bytes(), None);
        let mut doc = DocumentSession::from_loaded(opened);
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.refresh(&doc);
        let sign = doc.document().lines().last().expect("two Lines").id;
        c.targets = BTreeSet::from([sign]);
        assert!(c.add_typesetting_graph(0, "Sign", &mut doc));
        let graph = document_graphs(doc.document()).remove(0);
        assert_eq!(graph.style, "Sign; top");
        assert_eq!(graph.graph.expect("it reads").sources.len(), 1);
    }

    #[test]
    fn a_copy_of_a_file_with_moved_lines_keeps_its_own_chosen_line() {
        let mut signs = DocumentSession::from_loaded(load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\b1{note}one\n\
              Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,two\n",
        ));
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.refresh(&signs);
        let first = signs.document().lines().next().expect("two Lines").id;
        c.targets = BTreeSet::from([first]);
        assert!(c.add_typesetting_graph(0, "Sign", &mut signs));

        let file = encode_ass(signs.document().parts(), SaveOptions::default());
        let file = String::from_utf8(file).expect("text");
        let mut lines: Vec<&str> = file.lines().collect();
        let at = |text: &str| lines.iter().position(|line| line.ends_with(text));
        let (one, two) = (at("one").expect("kept"), at("two").expect("kept"));
        lines.swap(one, two);
        let moved = lines.join("\n");
        for file in [&file, &moved] {
            let copy = DocumentSession::from_loaded(load_ass(file.as_bytes()));
            c.refresh(&copy);
            let rows = c.sources(copy.document()).into_iter();
            let chosen: Vec<String> = rows.filter(|r| r.chosen).map(|r| r.text).collect();
            assert_eq!(chosen, ["one"]);
        }
    }

    #[test]
    fn an_apply_never_goes_to_another_file() {
        let mut song = DocumentSession::from_loaded(load_ass(
            b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ki{\\k50}ra\n",
        ));
        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_measure(Some(Arc::new(SquareLetters)));
        c.refresh(&song);
        assert!(c.new_graph(&mut song));
        let file = encode_ass(song.document().parts(), SaveOptions::default());
        let mut copy = DocumentSession::from_loaded(load_ass(&file));

        assert!(c.apply(false, &mut song));
        c.refresh(&copy);
        c.finish_apply_blocking(&mut copy);
        assert!(!c.apply_again(&mut copy));

        c.refresh(&song);
        assert!(c.apply(false, &mut song));
        add_graph(&mut song, "other", "Default", &NodeGraph::default(), None).expect("adds");
        c.finish_apply_blocking(&mut song);
        assert!(c.last_apply().is_some_and(|last| last.changed_meanwhile));
        c.refresh(&copy);
        assert!(!c.apply_again(&mut copy));
    }

    #[test]
    fn a_file_just_opened_shows_its_graphs() {
        let (_, doc) = trusted_document();
        let opened = DocumentSession::new(doc.document().clone(), false);
        let mut c = NodeEffectsController::new();
        c.refresh(&opened);
        assert_eq!(c.name(), "mine");
        assert!(c.has_lua() && !c.trusted());
    }

    #[test]
    fn inserted_lua_asks_unless_its_origin_is_the_users_or_ours() {
        for (origin, keeps) in [
            (InsertOrigin::Editor, true),
            (InsertOrigin::Shipped, true),
            (InsertOrigin::OwnLibrary { lua_approved: true }, true),
            (
                InsertOrigin::OwnLibrary {
                    lua_approved: false,
                },
                false,
            ),
            (InsertOrigin::ProjectLibrary, false),
            (InsertOrigin::Plugin, false),
            (InsertOrigin::Clipboard, false),
        ] {
            let (mut c, mut doc) = trusted_document();
            assert!(c.insert_graph(lua_graph("a = 1"), "same", origin, &mut doc));
            assert!(runs_lua(&mut c), "approved code from {origin:?}");
            assert!(c.insert_graph(lua_graph("b = 2"), "new", origin, &mut doc));
            assert_eq!(runs_lua(&mut c), keeps, "graph from {origin:?}");

            let (mut c, mut doc) = trusted_document();
            let nodes = lua_graph("b = 2");
            let view = with_pasted(c.view().expect("open"), &nodes, (0.0, 0.0)).graph;
            c.insert_in_view(view, &nodes, origin, &doc);
            assert_eq!(runs_lua(&mut c), keeps, "pending nodes from {origin:?}");
            c.commit(&mut doc);
            assert_eq!(runs_lua(&mut c), keeps, "nodes from {origin:?}");
            c.trust_document(&mut doc);
            assert!(runs_lua(&mut c));
        }
    }

    #[test]
    fn libraries_and_the_clipboard_tell_where_lua_came_from() {
        let root = std::env::temp_dir().join(format!("hikari-lua-origin-{}", std::process::id()));
        let with_libraries = |c: &mut NodeEffectsController| {
            c.set_library_folder(root.join("user"));
            c.set_project_folder(Some(&root.join("show")));
        };
        let runs_when_added = |tier: &str, name: &str| {
            let (mut c, mut doc) = trusted_document();
            with_libraries(&mut c);
            assert!(c.add_from_library(tier, name, &mut doc));
            runs_lua(&mut c)
        };

        let (mut c, mut doc) = trusted_document();
        with_libraries(&mut c);
        assert!(c.insert_graph(lua_graph("b = 2"), "lib", InsertOrigin::Editor, &mut doc));
        assert!(c.save_to_library("user", &mut doc));
        assert!(c.save_to_library("project", &mut doc));
        assert!(runs_when_added("user", "lib"));
        assert!(!runs_when_added("project", "lib"));
        c.set_selection(vec!["lua".to_owned()]);
        assert!(c.copy_selection());
        let copied = c.clipboard_text().to_owned();
        let mut other = DocumentSession::new_empty_ass();
        c.refresh(&other);
        assert!(c.insert_graph(lua_graph("a = 1"), "mine", InsertOrigin::Editor, &mut other));
        c.trust_document(&mut other);
        c.paste(0.0, 0.0, &other);
        assert!(runs_lua(&mut c));

        let (mut c, doc) = trusted_document();
        c.set_clipboard_text(copied);
        c.paste(0.0, 0.0, &doc);
        assert!(!runs_lua(&mut c));

        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        with_libraries(&mut c);
        let mut stranger = DocumentSession::new_empty_ass();
        c.refresh(&stranger);
        assert!(c.insert_graph(
            lua_graph("c = 3"),
            "lib",
            InsertOrigin::Editor,
            &mut stranger
        ));
        assert!(c.save_to_library("user", &mut stranger));
        assert!(!runs_when_added("user", "lib"));
        assert!(c.rename_in_library("user", "lib", "renamed"));
        assert!(!runs_when_added("user", "renamed"));

        std::fs::create_dir(root.join("user/node.lua-asks")).expect("blocks the mark");
        assert!(c.rename_graph("node", &mut stranger));
        assert!(!c.save_to_library("user", &mut stranger));
        assert!(!c.library_holds("user", "node"));
        assert_eq!(
            c.take_confirmation(),
            Some(Confirmation::NotSavedToLibrary {
                name: "node".to_owned()
            })
        );

        assert!(c.move_in_library("project", "lib"));
        assert!(!runs_when_added("user", "lib"));
        std::fs::remove_dir_all(&root).expect("removes");
    }

    #[test]
    fn image_node_inspector_explains_export_refusal_and_formats_file_field_for_hss_and_ass() {
        let root = std::env::temp_dir().join(format!("hikari-np-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("art")).unwrap();
        let bytes = b"fake-png-bytes-for-hash";
        std::fs::write(root.join("art/logo.png"), bytes).unwrap();
        let digest = hash_image_bytes(bytes);

        let mut c = NodeEffectsController::new();
        c.set_editable(true);
        c.set_project_folder(Some(&root));
        c.set_document_path(Some(&root.join("ep.ass")));
        let mut ass = DocumentSession::new_empty_ass();
        c.refresh(&ass);
        assert!(c.new_graph(&mut ass));
        let img = c
            .add_node("textures.image", 0.0, 0.0, None, None, &ass)
            .expect("image node");
        c.set_selection(vec![img.clone()]);
        let insp = c.inspector(ass.document()).expect("inspector");
        let note = insp
            .export_note
            .expect("textures.image explains why it cannot export");
        assert!(
            note.contains("template") || note.contains("templater"),
            "{note}"
        );

        c.set_field(
            &img,
            "file",
            &Value::String(format!("art/logo.png {digest}")),
            &ass,
        );
        let ass_node = c
            .view()
            .unwrap()
            .nodes
            .into_iter()
            .find(|n| n.id == img)
            .unwrap();
        assert_eq!(ass_node.fields["file"].as_str(), Some("art/logo.png"));

        let hss_source = "HikariSub Source 1\nseed: a2b3c4d5\n\n[style Default]\nfont: 60 Arial\n";
        let opened = hikari_hss_session::open_hss(hss_source.as_bytes(), None).document;
        let mut hss_session = DocumentSession::new(SubtitleDocument::new(opened), false);
        c.set_document_path(Some(&root.join("ep.hss")));
        c.refresh(&hss_session);
        assert!(c.new_graph(&mut hss_session));
        let hss_img = c
            .add_node("textures.image", 0.0, 0.0, None, None, &hss_session)
            .expect("hss image node");
        c.set_field(
            &hss_img,
            "file",
            &Value::String("art/logo.png".into()),
            &hss_session,
        );
        let hss_node = c
            .view()
            .unwrap()
            .nodes
            .into_iter()
            .find(|n| n.id == hss_img)
            .unwrap();
        assert_eq!(
            hss_node.fields["file"].as_str(),
            Some(format!("art/logo.png {digest}").as_str())
        );

        c.set_field(
            &hss_img,
            "file",
            &Value::String(format!("art\\missing.png {digest}")),
            &hss_session,
        );
        let edited_node = c
            .view()
            .unwrap()
            .nodes
            .into_iter()
            .find(|n| n.id == hss_img)
            .unwrap();
        assert_eq!(
            edited_node.fields["file"].as_str(),
            Some("art/missing.png"),
            "editing to an unreadable path must strip the stale SHA-256 and normalize slashes"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
