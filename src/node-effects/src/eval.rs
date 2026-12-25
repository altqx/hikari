use hikari_cmath_sys::ExactMaths;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use hikari_ass::ass_time_text;
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_seams::{
    AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, GlyphOutlinePort, GlyphStyle,
    LuaNodeExecutor, NodeCall, NodeColour, NodeDrawing, NodePoint, NodePortSpec, NodeTags,
    NodeValue, TextMeasurePort, TextOutline,
};
use hikari_shape::{CombineOp, Point, combine, read_drawing, write_drawing};
use hikari_subtitle::{
    Arranged, DocumentTime, IntField, Line, LineId, Record, SectionKind, SharedLine, TimeField,
};
use serde_json::Value;

use crate::build::{
    BuiltLine, BuiltPiece, MOVE_SENTINEL, MOVE_UNIT_FIELDS, MoveLuaPiece, PieceMove, PieceTiming,
    SeedContext, UnitKey, effective_graph_seed, effective_scope, eval_move_path_expression,
    format_built_line_with_moves, group_pieces, place_typesetting_line, port_type_to_protocol,
    to_centiseconds_ms,
};
use crate::catalogue::{
    PluginNodesHeld, PortType, field_spec, node_spec, plugin_node, plugin_of_node_type,
};
use crate::graph::{
    GraphNode, GraphProblem, GraphTarget, NodeGraph, NodePorts, document_graphs, flatten_graph,
    generated_effect, graph_name_of, is_generated_by, is_graph_name, node_field, node_ports,
    resolve_line_refs_with,
};
use crate::graph_blocks::{block_id, lines_with_a_maker, runs_its_own_graphs};
use crate::image_source::{
    DecodedImage, ImageSourcePort, decode_image_bytes, parse_image_file_field,
};
use crate::karaoke_layout::{
    ExtentsCache, LaidLine, Layout, LineOptions, MacroDialogueLine, Resolution, StyleColour,
    StyleInfo, Unit, lacks_script_resolution, layout_resolution_doc, stamp_script_resolution,
    written_script_resolution_doc,
};
use crate::math_ops::{self, MathPoint, Operands};
use crate::random::{self, RandomPlace, RandomScope};
use crate::source_tags::{
    SourceUnit, merge_source_and_graph_tags, read_source_tags, unit_source_tags,
};
use crate::tags::{
    TagPrecision, TagValueKind, format_tag_alpha, format_tag_colour, format_tag_int,
    format_tag_value, node_tag_default_value, node_tag_spec,
};
use crate::textures::{
    self, CellsOutput, ImageChannel, ImageRepeat, MAX_GENERATED_LINE_BYTES, MixOp, NoiseKind,
    PatternShape, Pt, Rect, Texture, TextureFields, TextureRecipe, TraceOptions, TraceRefusal,
};
use crate::validation::{is_lua_node, parse_move_path, validate_graph};

/// Severity of one [`NodeEffectProblem`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ProblemSeverity {
    #[default]
    Error,
    Warning,
}

/// One diagnostic emitted while validating, compiling, or evaluating a node graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeEffectProblem {
    pub node: String,
    pub line: Option<LineId>,
    pub message: String,
    pub severity: ProblemSeverity,
}

/// Timing and line count recorded for one `output.emit` node during a run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeEmitSummary {
    pub node: String,
    pub lines: usize,
    pub seconds: f64,
}

/// Captured first-line values for every evaluated node output port.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeValueTrace {
    pub values: BTreeMap<String, BTreeMap<String, NodeValue>>,
    pub textures: BTreeMap<String, TextureLook>,
}

/// How a texture node looks over the first Line's region.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextureLook {
    pub width: usize,
    pub height: usize,
    /// Row by row from the top left.
    pub rgb: Vec<[u8; 3]>,
    /// The size of the longest drawing Texture levels made, which one generated Line holds.
    pub drawing_bytes: Option<usize>,
}

/// Live progress and cooperative cancellation handle for [`run_node_effect`].
#[derive(Debug, Default)]
pub struct NodeEffectProgress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
    pub stop: Arc<AtomicBool>,
}

/// Where a generated Line is in what its graph makes from one source. Numbers count from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedPlace {
    /// The id of the Emit node.
    pub emit: String,
    /// `syl` or `furi` in the Line, then `char` in the syllable. Empty for the whole Line.
    pub units: Vec<(&'static str, usize)>,
    /// The text of the first unit.
    pub unit_text: Option<String>,
    /// The nodes that make several of one, the outer one first.
    pub loops: Vec<(String, usize)>,
}

fn number_from(index: i32) -> usize {
    usize::try_from(index).unwrap_or_default()
}

/// The nodes that add a loop to each element of `emit`, the outer one first.
fn loop_nodes(c: &Compiled, emit: usize) -> Vec<String> {
    let mut nodes = Vec::new();
    let mut at = emit;
    loop {
        at = c.nodes[at].inputs[c.nodes[at].in_idx("units")].node;
        if at == UNWIRED || matches!(c.nodes[at].kind, Kind::ForEach | Kind::Build) {
            nodes.reverse();
            return nodes;
        }
        if c.nodes[at].kind != Kind::InlineFx {
            nodes.push(c.nodes[at].graph.id.clone());
        }
    }
}

fn place_of(key: &[i32], line: &LaidLine, emit: &str, loops: &[String]) -> GeneratedPlace {
    let (kind, unit, ch) = (key[0], key[1], key[3]);
    let at = number_from(unit);
    let (units, unit) = match kind {
        0 => (Vec::new(), None),
        2 => (vec![("furi", at + 1)], line.furi.get(at)),
        _ if ch < 0 => (vec![("syl", at)], line.syls.get(at)),
        _ => (
            vec![("syl", at), ("char", number_from(ch) + 1)],
            line.syls.get(at),
        ),
    };
    let indices = key[4..].iter().copied().map(number_from);
    GeneratedPlace {
        emit: emit.to_owned(),
        units,
        unit_text: unit.map(|unit| unit.text.clone()),
        loops: loops.iter().cloned().zip(indices).collect(),
    }
}

#[derive(Debug)]
struct CachedEmit {
    lines: Vec<(Vec<i32>, Line)>,
    last_run: u64,
}

const MAX_CACHED_LINES: usize = 100_000;

/// Thread-safe cross-run cache of generated lines keyed by emit signature, line layout, and audio identity.
#[derive(Debug, Default)]
pub struct NodeEffectCache {
    lines: Mutex<BTreeMap<String, CachedEmit>>,
    runs: AtomicU64,
}

impl NodeEffectCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.lines.lock() {
            guard.clear();
        }
    }

    pub fn len(&self) -> usize {
        self.lines.lock().map_or(0, |g| g.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Past the limit, drops what `run` of the graph `name` didn't use.
    fn drop_unused(&self, name: &str, run: u64) {
        let Ok(mut cached) = self.lines.lock() else {
            return;
        };
        if cached.values().map(|emit| emit.lines.len()).sum::<usize>() > MAX_CACHED_LINES {
            let of_graph = format!("{name}\x1e");
            cached.retain(|key, emit| emit.last_run >= run || !key.starts_with(&of_graph));
        }
    }
}

/// Snapshot of audio state passed to `audio.peaks` and folded into cache keys.
pub struct AudioPeaksInput<'a> {
    pub port: &'a dyn AudioPeaksPort,
    pub identity: String,
}

/// Runtime options and service ports for [`run_node_effect`].
pub struct NodeEffectOptions<'a> {
    pub measure: Option<&'a dyn TextMeasurePort>,
    pub lua: Option<&'a dyn LuaNodeExecutor>,
    pub audio: Option<AudioPeaksInput<'a>>,
    pub glyphs: Option<&'a dyn GlyphOutlinePort>,
    pub images: Option<&'a dyn ImageSourcePort>,
    pub video: Option<Resolution>,
    pub sources: Option<BTreeSet<LineId>>,
    /// Further seeds for single source Lines.
    pub line_seeds: BTreeMap<LineId, u64>,
    /// What stands before the Lines, when the Document itself doesn't hold all of it.
    pub before_lines: Option<&'a SubtitleDocument>,
    pub trust_lua: bool,
    pub new_document: bool,
    pub threads: usize,
    pub cache: Option<&'a NodeEffectCache>,
    /// Whether the run tells the [`GeneratedPlace`] of each Line.
    pub wants_places: bool,
    pub progress: Option<&'a NodeEffectProgress>,
    pub trace: Option<&'a mut NodeValueTrace>,
}

impl Default for NodeEffectOptions<'_> {
    fn default() -> Self {
        Self {
            measure: None,
            lua: None,
            audio: None,
            glyphs: None,
            images: None,
            video: None,
            sources: None,
            line_seeds: BTreeMap::new(),
            before_lines: None,
            trust_lua: false,
            new_document: false,
            threads: 1,
            cache: None,
            wants_places: false,
            progress: None,
            trace: None,
        }
    }
}

/// Result of running a node graph over a document.
#[derive(Debug, Clone, Default)]
pub struct NodeEffectRun {
    pub name: String,
    pub ran: bool,
    pub complete: bool,
    pub typesetting: bool,
    pub sources: Vec<LineId>,
    pub applied: BTreeSet<LineId>,
    pub lines: Vec<Line>,
    /// One for each of `lines`, when the options ask for them.
    pub places: Vec<GeneratedPlace>,
    pub styles: Vec<Vec<Vec<u8>>>,
    pub resolution: Option<Resolution>,
    pub problems: Vec<NodeEffectProblem>,
    pub emits: Vec<NodeEmitSummary>,
    pub seconds: f64,
}

/// Resolved source/skip line IDs stored on a graph.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphChoice {
    pub lines: BTreeSet<LineId>,
    /// The ones the graph names but makes nothing from, as they have an effect or motion.
    pub taken: BTreeSet<LineId>,
    pub missing: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    ForEach,
    Repeat,
    Frames,
    ClipGradient,
    Array,
    Particles,
    TextureLevels,
    Highlights,
    InlineFx,
    Info,
    SourceTags,
    Number,
    Text,
    Colour,
    Point,
    Choose,
    Calculate,
    Compare,
    Progress,
    Random,
    Retime,
    Stagger,
    Tag,
    Tags,
    Move,
    Fade,
    Transform,
    Gradient,
    Shape,
    TextShape,
    CombineShapes,
    AudioPeaks,
    Join,
    Build,
    Emit,
    Lua,
    TextureNoise,
    TexturePattern,
    TextureSample,
    TextureCells,
    TextureMix,
    TextureAdjust,
    TextureImage,
    Trace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Constant,
    Line,
    Element,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitKind {
    Line = 0,
    Syl = 1,
    Char = 2,
    Furi = 3,
}

pub(crate) const UNWIRED: usize = usize::MAX;

#[derive(Debug, Clone)]
pub(crate) struct CInput {
    pub(crate) node: usize,
    pub(crate) port: usize,
    pub(crate) constant: NodeValue,
}

#[derive(Debug, Clone)]
pub(crate) struct TagRow {
    pub(crate) tag: String,
    pub(crate) value: Value,
    pub(crate) input: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CNode {
    pub(crate) graph: GraphNode,
    pub(crate) kind: Kind,
    pub(crate) ports: NodePorts,
    pub(crate) inputs: Vec<CInput>,
    first_slot: usize,
    level: Level,
    pub(crate) mode: String,
    pub(crate) flag: bool,
    pub(crate) relative: bool,
    pub(crate) keep_tags: bool,
    pub(crate) precision: TagPrecision,
    pub(crate) number: f64,
    pub(crate) text: String,
    pub(crate) move_path: String,
    pub(crate) move_timing: String,
    pub(crate) list: Vec<NodeValue>,
    pub(crate) tag_rows: Vec<TagRow>,
    pub(crate) texture: Option<TextureRecipe>,
    pub(crate) trace: Option<TraceOptions>,
    start: Option<f64>,
    end: Option<f64>,
    input_index: BTreeMap<String, usize>,
    output_index: BTreeMap<String, usize>,
}

impl CNode {
    pub(crate) fn in_idx(&self, name: &str) -> usize {
        self.input_index[name]
    }
}

pub(crate) struct Compiled {
    pub(crate) flat: NodeGraph,
    pub(crate) nodes: Vec<CNode>,
    slots: usize,
    pub(crate) emits: Vec<usize>,
    lua: Vec<usize>,
    emit_lua: Vec<Vec<usize>>,
    build_lua: BTreeMap<usize, Vec<usize>>,
    build_move_lua: BTreeMap<usize, Vec<usize>>,
    chars: bool,
    audio: bool,
    emit_signature: Vec<String>,
    pub(crate) problems: Vec<NodeEffectProblem>,
}

fn kind_of(node_type: &str) -> Option<Kind> {
    match node_type {
        "units.for_each" => Some(Kind::ForEach),
        "units.repeat" => Some(Kind::Repeat),
        "units.frames" => Some(Kind::Frames),
        "units.clip_gradient" => Some(Kind::ClipGradient),
        "units.array" => Some(Kind::Array),
        "units.particles" => Some(Kind::Particles),
        "units.texture_levels" => Some(Kind::TextureLevels),
        "textures.noise" => Some(Kind::TextureNoise),
        "textures.pattern" => Some(Kind::TexturePattern),
        "textures.sample" => Some(Kind::TextureSample),
        "textures.cells" => Some(Kind::TextureCells),
        "textures.mix" => Some(Kind::TextureMix),
        "textures.adjust" => Some(Kind::TextureAdjust),
        "textures.image" => Some(Kind::TextureImage),
        "drawings.trace" => Some(Kind::Trace),
        "units.highlights" => Some(Kind::Highlights),
        "units.inline_fx" => Some(Kind::InlineFx),
        "units.info" => Some(Kind::Info),
        "units.source_tags" => Some(Kind::SourceTags),
        "values.number" => Some(Kind::Number),
        "values.text" => Some(Kind::Text),
        "values.colour" => Some(Kind::Colour),
        "values.point" => Some(Kind::Point),
        "values.choose" => Some(Kind::Choose),
        "math.calculate" => Some(Kind::Calculate),
        "math.compare" => Some(Kind::Compare),
        "math.progress" => Some(Kind::Progress),
        "math.random" => Some(Kind::Random),
        "time.retime" => Some(Kind::Retime),
        "time.stagger" => Some(Kind::Stagger),
        "tags.tag" => Some(Kind::Tag),
        "tags.tags" => Some(Kind::Tags),
        "tags.move" => Some(Kind::Move),
        "tags.fade" => Some(Kind::Fade),
        "tags.transform" => Some(Kind::Transform),
        "colours.gradient" => Some(Kind::Gradient),
        "drawings.shape" => Some(Kind::Shape),
        "drawings.text" => Some(Kind::TextShape),
        "drawings.combine" => Some(Kind::CombineShapes),
        "audio.peaks" => Some(Kind::AudioPeaks),
        "text.join" => Some(Kind::Join),
        "output.build" => Some(Kind::Build),
        "output.emit" => Some(Kind::Emit),
        "lua.code" => Some(Kind::Lua),
        _ => None,
    }
}

const MAX_EXPANDED_ELEMENTS: usize = 100_000;

pub(crate) fn colour_of(value: &Value) -> NodeColour {
    let Some(s) = value.as_str() else {
        return NodeColour::default();
    };
    if s.len() < 7 {
        return NodeColour::default();
    }
    let hex = |at: usize| {
        s.get(at..at + 2)
            .and_then(|pair| i32::from_str_radix(pair, 16).ok())
            .unwrap_or(0)
    };
    NodeColour {
        r: hex(1),
        g: hex(3),
        b: hex(5),
    }
}

pub(crate) fn constant_of(value: &Value, port_type: PortType) -> NodeValue {
    match port_type {
        PortType::Text => NodeValue::Text(value.as_str().unwrap_or("").to_owned()),
        PortType::Colour => NodeValue::Colour(colour_of(value)),
        PortType::Point => {
            if let Some(arr) = value.as_array()
                && arr.len() >= 2
            {
                NodeValue::Point(NodePoint {
                    x: arr[0].as_f64().unwrap_or(0.0),
                    y: arr[1].as_f64().unwrap_or(0.0),
                })
            } else {
                NodeValue::Point(NodePoint::default())
            }
        }
        PortType::Bool => NodeValue::Bool(value.as_bool().unwrap_or(false)),
        PortType::Tags => NodeValue::Tags(NodeTags::default()),
        PortType::Drawing => NodeValue::Drawing(NodeDrawing {
            commands: value.as_str().unwrap_or("").to_owned(),
            scale: 1,
        }),
        _ => NodeValue::Number(value.as_f64().unwrap_or(0.0)),
    }
}

pub(crate) fn to_thousandths(v: f64) -> f64 {
    (v * 1000.0 + 0.5).floor() / 1000.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WholeRectangle {
    x1: i64,
    y1: i64,
    x2: i64,
    y2: i64,
}

fn whole_rectangle(d: &NodeDrawing) -> Option<WholeRectangle> {
    if d.scale < 1 {
        return None;
    }
    let scale = 2.0_f64.powi(1 - d.scale);
    let tokens: Vec<&str> = d.commands.split_whitespace().collect();
    let parse_coord = |tok: &str| -> Option<i64> {
        let t = tok.strip_prefix('+').unwrap_or(tok);
        let v = t.parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        let scaled = v * scale;
        if !scaled.is_finite() || scaled.trunc() != scaled || !(-1e15..=1e15).contains(&scaled) {
            return None;
        }
        Some(scaled as i64)
    };

    let mut pts: Vec<(i64, i64)> = Vec::new();
    let mut cmd = 0u8;
    let mut moves = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i];
        if tok.len() == 1 && tok.as_bytes()[0].is_ascii_alphabetic() {
            cmd = tok.as_bytes()[0];
            i += 1;
            if cmd == b'm' {
                moves += 1;
                if moves > 1 {
                    return None;
                }
                continue;
            }
            if cmd == b'l' {
                if moves == 0 {
                    return None;
                }
                continue;
            }
            return None;
        }
        if (cmd != b'm' && cmd != b'l') || i + 1 >= tokens.len() || (cmd == b'm' && !pts.is_empty())
        {
            return None;
        }
        let x = parse_coord(tokens[i])?;
        let y = parse_coord(tokens[i + 1])?;
        pts.push((x, y));
        i += 2;
    }

    let mut clean: Vec<(i64, i64)> = Vec::new();
    for p in pts {
        if clean.last() != Some(&p) {
            clean.push(p);
        }
    }
    while clean.len() > 1 && clean.last() == clean.first() {
        clean.pop();
    }
    let mut changed = true;
    while changed && clean.len() >= 4 {
        changed = false;
        let n = clean.len();
        for idx in 0..n {
            let prev = clean[(idx + n - 1) % n];
            let cur = clean[idx];
            let next = clean[(idx + 1) % n];
            let horiz = prev.1 == cur.1
                && cur.1 == next.1
                && ((prev.0 < cur.0 && cur.0 < next.0) || (prev.0 > cur.0 && cur.0 > next.0));
            let vert = prev.0 == cur.0
                && cur.0 == next.0
                && ((prev.1 < cur.1 && cur.1 < next.1) || (prev.1 > cur.1 && cur.1 > next.1));
            if horiz || vert {
                clean.remove(idx);
                changed = true;
                break;
            }
        }
    }
    if clean.len() != 4 {
        return None;
    }
    let mut first_axis = -1i32;
    for idx in 0..4 {
        let a = clean[idx];
        let b = clean[(idx + 1) % 4];
        let horiz = a.1 == b.1 && a.0 != b.0;
        let vert = a.0 == b.0 && a.1 != b.1;
        if !horiz && !vert {
            return None;
        }
        let axis = if horiz { 0 } else { 1 };
        if idx == 0 {
            first_axis = axis;
        } else if axis != ((first_axis + idx as i32) & 1) {
            return None;
        }
    }
    let min_x = clean.iter().map(|p| p.0).min().unwrap_or(0);
    let max_x = clean.iter().map(|p| p.0).max().unwrap_or(0);
    let min_y = clean.iter().map(|p| p.1).min().unwrap_or(0);
    let max_y = clean.iter().map(|p| p.1).max().unwrap_or(0);
    Some(WholeRectangle {
        x1: min_x,
        y1: min_y,
        x2: max_x,
        y2: max_y,
    })
}

fn refusal_reason(refusal: TraceRefusal) -> &'static str {
    match refusal {
        TraceRefusal::TooManySamples => {
            "samples more than 4 000 000 points: use a larger cell or a smaller region"
        }
        TraceRefusal::TooManyPieces => {
            "makes more than 200 000 pieces: use a larger size or a smaller region"
        }
    }
}

pub(crate) fn clip_tag_of(tag: &str, d: &NodeDrawing) -> String {
    if let Some(rect) = whole_rectangle(d) {
        return format!("\\{tag}({},{},{},{})", rect.x1, rect.y1, rect.x2, rect.y2);
    }
    if d.scale != 1 {
        format!("\\{tag}({},{})", d.scale, d.commands)
    } else {
        format!("\\{tag}({})", d.commands)
    }
}

fn upstream_signature(c: &Compiled, node: usize, seen: &mut BTreeSet<usize>) -> String {
    if !seen.insert(node) {
        return String::new();
    }
    let n = &c.nodes[node];
    let fields_json = serde_json::to_string(&n.graph.fields).unwrap_or_default();
    let mut out = format!("{}|{}|{}|", n.graph.id, n.graph.node_type, fields_json);
    if n.kind == Kind::Lua || n.kind == Kind::TextureImage {
        out.push_str(&n.text);
        out.push('|');
    }
    for inp in &n.inputs {
        if inp.node != UNWIRED {
            out.push_str(&format!("{}.{};", c.nodes[inp.node].graph.id, inp.port));
        }
    }
    out.push('\n');
    for inp in &n.inputs {
        if inp.node != UNWIRED {
            out.push_str(&upstream_signature(c, inp.node, seen));
        }
    }
    out
}

pub(crate) enum ImageLoading<'a> {
    Skip,
    Load(Option<&'a dyn ImageSourcePort>),
}

pub(crate) fn compile(flat: NodeGraph, images: ImageLoading<'_>) -> Compiled {
    let mut c = Compiled {
        flat: flat.clone(),
        nodes: Vec::new(),
        slots: 0,
        emits: Vec::new(),
        lua: Vec::new(),
        emit_lua: Vec::new(),
        build_lua: BTreeMap::new(),
        build_move_lua: BTreeMap::new(),
        chars: false,
        audio: false,
        emit_signature: Vec::new(),
        problems: Vec::new(),
    };
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut loaded_images: BTreeMap<String, Arc<DecodedImage>> = BTreeMap::new();

    for g in &flat.nodes {
        let plugin = plugin_node(&g.node_type);
        let kind_opt = kind_of(&g.node_type);
        let ports = match node_ports(g) {
            Ok(p) if plugin.is_some() || kind_opt.is_some() => p,
            Ok(_) => {
                c.problems.push(NodeEffectProblem {
                    node: g.id.clone(),
                    line: None,
                    message: format!("has the unknown type \"{}\"", g.node_type),
                    severity: ProblemSeverity::Error,
                });
                return c;
            }
            Err(err) => {
                c.problems.push(NodeEffectProblem {
                    node: g.id.clone(),
                    line: None,
                    message: err.message,
                    severity: ProblemSeverity::Error,
                });
                return c;
            }
        };
        let kind = if plugin.is_some() {
            Kind::Lua
        } else {
            kind_opt.unwrap()
        };

        let mut input_index = BTreeMap::new();
        let mut inputs = Vec::with_capacity(ports.inputs.len());
        let spec = node_spec(&g.node_type);
        for (i, p) in ports.inputs.iter().enumerate() {
            input_index.insert(p.name.clone(), i);
            let field_val = node_field(g, &p.name);
            let _has_field = spec.as_ref().and_then(|s| field_spec(s, &p.name)).is_some()
                && !field_val.is_null();
            inputs.push(CInput {
                node: UNWIRED,
                port: 0,
                constant: constant_of(&field_val, p.port_type),
            });
        }
        let mut output_index = BTreeMap::new();
        for (i, p) in ports.outputs.iter().enumerate() {
            output_index.insert(p.name.clone(), i);
        }
        let first_slot = c.slots;
        c.slots += ports.outputs.len().max(1);

        let text_field = |name: &str| node_field(g, name).as_str().unwrap_or("").to_owned();
        let bool_field = |name: &str| node_field(g, name).as_bool().unwrap_or(false);
        let num_field = |name: &str| node_field(g, name).as_f64().unwrap_or(0.0);
        let precision = TagPrecision::from_json(&node_field(g, "precision"));

        let mut n = CNode {
            graph: g.clone(),
            kind,
            ports,
            inputs,
            first_slot,
            level: Level::Constant,
            mode: String::new(),
            flag: false,
            relative: false,
            keep_tags: false,
            precision,
            number: 0.0,
            text: String::new(),
            move_path: String::new(),
            move_timing: String::new(),
            list: Vec::new(),
            tag_rows: Vec::new(),
            texture: None,
            trace: None,
            start: None,
            end: None,
            input_index,
            output_index,
        };

        match n.kind {
            Kind::ForEach => {
                n.mode = text_field("unit");
                n.flag = bool_field("skip_blank");
                n.keep_tags = bool_field("keep_tags");
                c.chars = c.chars || n.mode == "char";
            }
            Kind::Frames => {
                n.start = node_field(g, "start").as_f64();
                n.end = node_field(g, "end").as_f64();
            }
            Kind::AudioPeaks => {
                c.audio = true;
                n.start = node_field(g, "start").as_f64();
                n.end = node_field(g, "end").as_f64();
                n.mode = text_field("anchor");
                n.number = num_field("smoothing");
            }
            Kind::Choose => {
                n.mode = text_field("type");
                let pt = n
                    .ports
                    .outputs
                    .first()
                    .map_or(PortType::Number, |p| p.port_type);
                if let Some(arr) = node_field(g, "values").as_array() {
                    for v in arr {
                        n.list.push(constant_of(v, pt));
                    }
                }
            }
            Kind::Gradient | Kind::ClipGradient => {
                n.mode = text_field("direction");
                if let Some(arr) = node_field(g, "colours").as_array() {
                    for v in arr {
                        n.list.push(NodeValue::Colour(colour_of(v)));
                    }
                }
            }
            Kind::Array => {
                n.mode = text_field("shape");
                n.relative = bool_field("relative");
            }
            Kind::Particles => {
                n.mode = text_field("area");
                n.text = text_field("scope");
                n.number = num_field("seed");
            }
            Kind::Highlights => {
                n.flag = bool_field("skip_blank");
            }
            Kind::TextureLevels => {
                n.mode = text_field("region");
                if let Some(arr) = node_field(g, "colours").as_array() {
                    for v in arr {
                        n.list.push(NodeValue::Colour(colour_of(v)));
                    }
                }
                n.trace = Some(TraceOptions {
                    levels: num_field("levels").clamp(2.0, 16.0) as usize,
                    cell: num_field("cell"),
                    tolerance: num_field("tolerance"),
                    blocky: text_field("mode") == "blocky",
                    banded: text_field("layers") == "banded",
                    scale: num_field("scale").clamp(1.0, 16.0) as i32,
                });
            }
            Kind::TextureNoise => {
                n.text = text_field("scope");
                n.number = num_field("seed");
                n.texture = Some(TextureRecipe::Source(TextureFields::Noise {
                    kind: if text_field("kind") == "value" {
                        NoiseKind::Value
                    } else {
                        NoiseKind::Gradient
                    },
                    size: num_field("size"),
                    octaves: num_field("octaves").clamp(1.0, 8.0) as u32,
                    roughness: num_field("roughness"),
                    detail: num_field("detail"),
                    period: num_field("period"),
                    unit_space: text_field("space") == "unit",
                }));
            }
            Kind::TexturePattern => {
                let (cos, sin) = textures::turn_of(num_field("angle"));
                let point = |name: &str| match constant_of(&node_field(g, name), PortType::Point) {
                    NodeValue::Point(p) => Pt { x: p.x, y: p.y },
                    _ => Pt::default(),
                };
                n.texture = Some(TextureRecipe::Source(TextureFields::Pattern {
                    shape: match text_field("shape").as_str() {
                        "checkers" => PatternShape::Checkers,
                        "rings" => PatternShape::Rings,
                        "linear" => PatternShape::Linear,
                        "radial" => PatternShape::Radial,
                        _ => PatternShape::Stripes,
                    },
                    size: num_field("size"),
                    ratio: num_field("ratio"),
                    cos,
                    sin,
                    from: point("from"),
                    to: point("to"),
                    unit_space: text_field("space") == "unit",
                }));
            }
            Kind::TextureCells => {
                n.text = text_field("scope");
                n.number = num_field("seed");
                n.texture = Some(TextureRecipe::Source(TextureFields::Cells {
                    size: num_field("size"),
                    jitter: num_field("jitter"),
                    output: match text_field("output").as_str() {
                        "edge" => CellsOutput::Edge,
                        "cell" => CellsOutput::Cell,
                        _ => CellsOutput::Distance,
                    },
                    unit_space: text_field("space") == "unit",
                }));
            }
            Kind::TextureMix => {
                n.texture = Some(TextureRecipe::Mix(match text_field("op").as_str() {
                    "add" => MixOp::Add,
                    "multiply" => MixOp::Multiply,
                    "minimum" => MixOp::Minimum,
                    "maximum" => MixOp::Maximum,
                    _ => MixOp::Mix,
                }));
            }
            Kind::TextureAdjust => {
                n.texture = Some(TextureRecipe::Adjust {
                    low: num_field("low"),
                    high: num_field("high"),
                    invert: bool_field("invert"),
                });
            }
            Kind::TextureImage => {
                let scale = num_field("scale");
                let channel = match text_field("channel").as_str() {
                    "alpha" => ImageChannel::Alpha,
                    "red" => ImageChannel::Red,
                    "green" => ImageChannel::Green,
                    "blue" => ImageChannel::Blue,
                    _ => ImageChannel::Luma,
                };
                let repeat = match text_field("repeat").as_str() {
                    "tile" => ImageRepeat::Tile,
                    _ => ImageRepeat::None,
                };
                let unit_space = text_field("space") == "unit";
                let decoded = match images {
                    ImageLoading::Skip => Some(Arc::new(DecodedImage::empty())),
                    ImageLoading::Load(None) => {
                        c.problems.push(NodeEffectProblem {
                            node: g.id.clone(),
                            line: None,
                            message: "save the file first so the image path can be resolved"
                                .to_owned(),
                            severity: ProblemSeverity::Error,
                        });
                        None
                    }
                    ImageLoading::Load(Some(port)) => {
                        let raw = text_field("file");
                        let (rel, expected_sha256) = parse_image_file_field(&raw);
                        let loaded = if let Some(cached) = loaded_images.get(rel) {
                            Some(Arc::clone(cached))
                        } else {
                            match port
                                .load_image(rel)
                                .and_then(|bytes| decode_image_bytes(&bytes))
                            {
                                Ok(img) => {
                                    let img = Arc::new(img);
                                    loaded_images.insert(rel.to_owned(), Arc::clone(&img));
                                    Some(img)
                                }
                                Err(err) => {
                                    c.problems.push(NodeEffectProblem {
                                        node: g.id.clone(),
                                        line: None,
                                        message: err.to_string(),
                                        severity: ProblemSeverity::Error,
                                    });
                                    None
                                }
                            }
                        };
                        if let Some(img) = &loaded
                            && let Some(expected) = expected_sha256
                            && img.sha256 != expected
                        {
                            c.problems.push(NodeEffectProblem {
                                node: g.id.clone(),
                                line: None,
                                message: format!(
                                    "image \"{rel}\" changed on disk since its SHA-256 was recorded"
                                ),
                                severity: ProblemSeverity::Warning,
                            });
                        }
                        loaded
                    }
                };
                if let Some(image) = decoded {
                    n.text = image.sha256.clone();
                    n.texture = Some(TextureRecipe::Source(TextureFields::Image {
                        image,
                        scale,
                        channel,
                        repeat,
                        unit_space,
                    }));
                }
            }
            Kind::Trace => {
                n.mode = text_field("region");
                n.number = num_field("padding");
                n.trace = Some(TraceOptions {
                    levels: 1,
                    cell: num_field("cell"),
                    tolerance: num_field("tolerance"),
                    blocky: text_field("mode") == "blocky",
                    banded: false,
                    scale: num_field("scale").clamp(1.0, 16.0) as i32,
                });
            }
            Kind::InlineFx => {
                n.text = text_field("fx");
            }
            Kind::Calculate => {
                n.mode = text_field("op");
                n.text = text_field("ease");
            }
            Kind::Compare | Kind::CombineShapes => {
                n.mode = text_field("op");
            }
            Kind::Progress => {
                n.mode = text_field("ease");
            }
            Kind::Random => {
                n.mode = text_field("scope");
                n.number = num_field("seed");
            }
            Kind::Retime => {
                n.mode = text_field("mode");
            }
            Kind::Stagger => {
                n.mode = text_field("from");
            }
            Kind::Tag => {
                n.mode = text_field("tag");
                n.text = text_field("drawing");
                if let Some(arr) = node_field(g, "fade").as_array() {
                    for v in arr {
                        n.list.push(NodeValue::Number(v.as_f64().unwrap_or(0.0)));
                    }
                }
            }
            Kind::Tags => {
                if let Some(rows) = node_field(g, "tags").as_array() {
                    for row in rows {
                        let tag = row
                            .get("tag")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let value = row
                            .get("value")
                            .cloned()
                            .unwrap_or_else(|| node_tag_default_value(&tag));
                        let input = row.get("input").and_then(Value::as_bool).unwrap_or(false);
                        if input && let Some(&idx) = n.input_index.get(&tag) {
                            let pt = n.ports.inputs[idx].port_type;
                            n.inputs[idx].constant = constant_of(&value, pt);
                        }
                        n.tag_rows.push(TagRow { tag, value, input });
                    }
                }
            }
            Kind::Move => {
                n.flag = bool_field("timed");
                n.relative = bool_field("relative");
                n.mode = text_field("mode");
                n.move_path = text_field("path");
                n.text = text_field("path_expression");
                n.move_timing = text_field("timing");
            }
            Kind::Transform => {
                n.flag = bool_field("timed");
            }
            Kind::Shape => {
                n.text = text_field("shape");
                n.number = num_field("scale");
            }
            Kind::Join => {
                n.mode = text_field("unit_text");
            }
            Kind::Build => {
                n.mode = text_field("per");
                n.text = text_field("scope");
                n.number = num_field("seed");
            }
            Kind::Emit => {
                n.mode = text_field("unit_text");
                n.number = num_field("order");
            }
            Kind::Lua => {
                n.text = match plugin {
                    Some(p) => p.code.clone(),
                    None => text_field("code"),
                };
            }
            _ => {}
        }

        index.insert(g.id.clone(), c.nodes.len());
        c.nodes.push(n);
    }

    for w in &flat.wires {
        let Some(&from_idx) = index.get(&w.from.node) else {
            continue;
        };
        let Some(&to_idx) = index.get(&w.to.node) else {
            continue;
        };
        let Some(&from_port) = c.nodes[from_idx].output_index.get(&w.from.port) else {
            continue;
        };
        let Some(&to_port) = c.nodes[to_idx].input_index.get(&w.to.port) else {
            continue;
        };
        c.nodes[to_idx].inputs[to_port].node = from_idx;
        c.nodes[to_idx].inputs[to_port].port = from_port;
    }

    let mut state = vec![0u8; c.nodes.len()];
    fn compute_level(nodes: &mut [CNode], state: &mut [u8], i: usize) {
        if state[i] != 0 {
            return;
        }
        state[i] = 1;
        if nodes[i].kind == Kind::Build {
            nodes[i].level = Level::Element;
        }
        let mut l = Level::Constant;
        let deps: Vec<usize> = nodes[i]
            .inputs
            .iter()
            .filter_map(|inp| (inp.node != UNWIRED).then_some(inp.node))
            .collect();
        for dep in deps {
            compute_level(nodes, state, dep);
            l = l.max(nodes[dep].level);
        }
        let n = &mut nodes[i];
        match n.kind {
            Kind::ForEach
            | Kind::Repeat
            | Kind::Frames
            | Kind::ClipGradient
            | Kind::Array
            | Kind::Particles
            | Kind::TextureLevels
            | Kind::Highlights
            | Kind::InlineFx
            | Kind::Info
            | Kind::SourceTags
            | Kind::AudioPeaks
            | Kind::Retime
            | Kind::Lua
            | Kind::TextShape
            | Kind::Trace
            | Kind::Build => l = Level::Element,
            Kind::Random => {
                l = if n.mode == "graph" || n.mode == "line" {
                    l.max(Level::Line)
                } else {
                    Level::Element
                };
            }
            Kind::Move => {
                if n.mode == "pieces" || n.relative {
                    l = Level::Element;
                }
            }
            Kind::Join => l = Level::Line,
            Kind::TextureNoise | Kind::TexturePattern | Kind::TextureCells | Kind::TextureImage => {
                let unit_space =
                    matches!(&n.texture, Some(TextureRecipe::Source(f)) if f.unit_space());
                let per_line = matches!(n.kind, Kind::TexturePattern | Kind::TextureImage)
                    || n.text == "graph"
                    || n.text == "line";
                l = if unit_space || !per_line {
                    Level::Element
                } else {
                    l.max(Level::Line)
                };
            }
            _ => {}
        }
        n.level = l;
    }
    for i in 0..c.nodes.len() {
        compute_level(&mut c.nodes, &mut state, i);
    }

    for i in 0..c.nodes.len() {
        if c.nodes[i].kind == Kind::Emit {
            c.emits.push(i);
        }
        if c.nodes[i].kind == Kind::Lua || is_lua_node(&c.nodes[i].graph) {
            c.lua.push(i);
        }
    }
    c.emits.sort_by(|&a, &b| {
        c.nodes[a]
            .number
            .partial_cmp(&c.nodes[b].number)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    fn collect_lua(c: &Compiled, start: usize, from_build: bool, move_expr: bool) -> Vec<usize> {
        let mut lua = Vec::new();
        let mut visited = BTreeSet::new();
        fn walk(
            c: &Compiled,
            start: usize,
            from_build: bool,
            move_expr: bool,
            i: usize,
            visited: &mut BTreeSet<usize>,
            lua: &mut Vec<usize>,
        ) {
            if !visited.insert(i) {
                return;
            }
            if i != start && c.nodes[i].kind == Kind::Build {
                return;
            }
            let n = &c.nodes[i];
            for (k, inp) in n.inputs.iter().enumerate() {
                if from_build && i == start && n.ports.inputs[k].name == "units" {
                    continue;
                }
                if inp.node != UNWIRED {
                    walk(c, start, from_build, move_expr, inp.node, visited, lua);
                }
            }
            if if move_expr {
                n.kind == Kind::Move && is_lua_node(&n.graph)
            } else {
                n.kind == Kind::Lua
            } {
                lua.push(i);
            }
        }
        walk(
            c,
            start,
            from_build,
            move_expr,
            start,
            &mut visited,
            &mut lua,
        );
        lua
    }

    for i in 0..c.nodes.len() {
        if c.nodes[i].kind == Kind::Build {
            let bl = collect_lua(&c, i, true, false);
            c.build_lua.insert(i, bl);
            let moves = collect_lua(&c, i, true, true);
            if !moves.is_empty() {
                c.build_move_lua.insert(i, moves);
            }
        }
    }
    for &e in &c.emits {
        let mut seen = BTreeSet::new();
        c.emit_signature.push(upstream_signature(&c, e, &mut seen));
        c.emit_lua.push(collect_lua(&c, e, false, false));
    }
    c
}

fn node_colour(c: StyleColour) -> NodeColour {
    NodeColour {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

fn line_alignment(line: &LaidLine, style: &StyleInfo) -> i32 {
    if line.kara.halign.is_empty() || line.kara.valign.is_empty() {
        return style.align;
    }
    let col = match line.kara.halign.as_str() {
        "left" => 1,
        "center" => 2,
        _ => 3,
    };
    let row = match line.kara.valign.as_str() {
        "bottom" => 0,
        "middle" => 3,
        _ => 6,
    };
    col + row
}

fn region_of(unit: &Unit, pad: f64) -> Rect {
    Rect {
        left: (unit.left - pad).floor(),
        top: (unit.top - pad).floor(),
        right: (unit.right + pad).ceil(),
        bottom: (unit.bottom + pad).ceil(),
    }
}

fn grey(v: f64) -> [u8; 3] {
    [(v * 255.0).round() as u8; 3]
}

fn rgb_of(colour: NodeColour) -> [u8; 3] {
    [colour.r, colour.g, colour.b].map(|channel| channel.clamp(0, 255) as u8)
}

pub(crate) fn gradient_at(stops: &[NodeValue], progress: f64) -> NodeColour {
    if stops.is_empty() {
        return NodeColour::default();
    }
    let first = match stops[0] {
        NodeValue::Colour(c) => c,
        _ => NodeColour::default(),
    };
    let p = progress.clamp(0.0, 1.0);
    if stops.len() == 1 || p.is_nan() {
        return first;
    }
    let at = p * (stops.len() - 1) as f64;
    let k = (at as usize).min(stops.len() - 2);
    let f = at - k as f64;
    let a = match stops[k] {
        NodeValue::Colour(c) => c,
        _ => NodeColour::default(),
    };
    let b = match stops[k + 1] {
        NodeValue::Colour(c) => c,
        _ => NodeColour::default(),
    };
    let chan = |x: i32, y: i32| (f64::from(x) + f64::from(y - x) * f + 0.5).floor() as i32;
    NodeColour {
        r: chan(a.r, b.r),
        g: chan(a.g, b.g),
        b: chan(a.b, b.b),
    }
}

struct PathStop {
    at: NodePoint,
    angle: f64,
}

fn path_stops(drawing: &NodeDrawing, count: usize) -> Result<Vec<PathStop>, String> {
    if count > MAX_EXPANDED_ELEMENTS {
        return Err(format!(
            "expands past the limit of {MAX_EXPANDED_ELEMENTS} elements"
        ));
    }
    let tokens: Vec<&str> = drawing.commands.split_whitespace().collect();
    let scale = 2.0_f64.powi(1 - drawing.scale.max(1));
    let mut segments: Vec<(NodePoint, NodePoint)> = Vec::new();
    let mut pen = NodePoint::default();
    let mut command = 0u8;
    let mut i = 0usize;

    let read_coord = |at: usize| -> Option<NodePoint> {
        if at + 1 >= tokens.len() {
            return None;
        }
        let x = tokens[at].parse::<f64>().ok()?;
        let y = tokens[at + 1].parse::<f64>().ok()?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        Some(NodePoint {
            x: x * scale,
            y: y * scale,
        })
    };

    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].as_bytes()[0].is_ascii_alphabetic() {
            command = tokens[i].as_bytes()[0];
            i += 1;
            if !matches!(command, b'm' | b'n' | b'l' | b'b') {
                return Err("uses a path command other than m, n, l and b".to_owned());
            }
            continue;
        }
        if command == b'b' {
            let (Some(p1), Some(p2), Some(p3)) =
                (read_coord(i), read_coord(i + 2), read_coord(i + 4))
            else {
                return Err("has a path that is not drawing commands".to_owned());
            };
            const PIECES: usize = 16;
            let mut last = pen;
            for k in 1..=PIECES {
                let t = k as f64 / PIECES as f64;
                let u = 1.0 - t;
                let eval = |a: f64, b: f64, c: f64, d: f64| {
                    u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
                };
                let next = NodePoint {
                    x: eval(pen.x, p1.x, p2.x, p3.x),
                    y: eval(pen.y, p1.y, p2.y, p3.y),
                };
                segments.push((last, next));
                last = next;
            }
            pen = p3;
            i += 6;
            continue;
        }
        let Some(p) = read_coord(i) else {
            return Err("has a path that is not drawing commands".to_owned());
        };
        if command == 0 {
            return Err("has a path that is not drawing commands".to_owned());
        }
        if command == b'l' {
            segments.push((pen, p));
        }
        pen = p;
        i += 2;
    }

    let total: f64 = segments
        .iter()
        .map(|(a, b)| (b.x - a.x).exact_hypot(b.y - a.y))
        .sum();
    if !total.is_finite() || total <= 0.0 {
        return Err("has a path with no length".to_owned());
    }
    let mut stops = Vec::with_capacity(count);
    let mut at = 0usize;
    let mut walked = 0.0_f64;
    for k in 0..count {
        let target = if count > 1 {
            total * k as f64 / (count - 1) as f64
        } else {
            0.0
        };
        while at + 1 < segments.len() {
            let seg_len = (segments[at].1.x - segments[at].0.x)
                .exact_hypot(segments[at].1.y - segments[at].0.y);
            if walked + seg_len < target {
                walked += seg_len;
                at += 1;
            } else {
                break;
            }
        }
        let (a, b) = segments[at];
        let len = (b.x - a.x).exact_hypot(b.y - a.y);
        let f = if len > 0.0 {
            ((target - walked) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let angle = (-(b.y - a.y)).exact_atan2(b.x - a.x) * 180.0 / PI;
        stops.push(PathStop {
            at: NodePoint {
                x: to_thousandths(a.x + (b.x - a.x) * f),
                y: to_thousandths(a.y + (b.y - a.y) * f),
            },
            angle: to_thousandths(angle),
        });
    }
    Ok(stops)
}

#[derive(Debug, Clone)]
struct Loop {
    node: usize,
    index: i32,
    count: i32,
    start: f64,
    end: f64,
    from: NodePoint,
    to: NodePoint,
    value: f64,
    drawing: Option<Arc<String>>,
}

impl Loop {
    fn at(node: usize, index: i32, count: i32) -> Self {
        Self {
            node,
            index,
            count,
            start: 0.0,
            end: 0.0,
            from: NodePoint::default(),
            to: NodePoint::default(),
            value: 0.0,
            drawing: None,
        }
    }
}

#[derive(Debug, Clone)]
struct Element {
    kind: UnitKind,
    syl: i32,
    ch: i32,
    furi: i32,
    index: i32,
    count: i32,
    loops: Vec<Loop>,
    timed: Option<usize>,
    built: Option<usize>,
    piece_owner: usize,
    piece_span: Option<(f64, f64)>,
    keep_tags: bool,
}

impl Element {
    fn new(kind: UnitKind, syl: i32, ch: i32, furi: i32) -> Self {
        Self {
            kind,
            syl,
            ch,
            furi,
            index: 1,
            count: 1,
            loops: Vec::new(),
            timed: None,
            built: None,
            piece_owner: UNWIRED,
            piece_span: None,
            keep_tags: false,
        }
    }
}

type Memo = Vec<Option<NodeValue>>;

struct RunProblems {
    out: Vec<NodeEffectProblem>,
    line: LineId,
}

impl RunProblems {
    fn add(
        &mut self,
        node: impl Into<String>,
        message: impl Into<String>,
        severity: ProblemSeverity,
    ) {
        let p = NodeEffectProblem {
            node: node.into(),
            line: Some(self.line),
            message: message.into(),
            severity,
        };
        if !self.out.contains(&p) {
            self.out.push(p);
        }
    }
}

struct Generated {
    key: Vec<i32>,
    line: Line,
}

fn line_from_macro(d: &MacroDialogueLine) -> Line {
    let time_of = |ms: i64| {
        let ms = ms.max(0);
        TimeField {
            lexeme: ass_time_text(ms).into_bytes(),
            value: DocumentTime::from_microseconds(ms.saturating_mul(1000)),
        }
    };
    Line {
        id: LineId(0),
        comment: d.comment,
        layer: IntField {
            lexeme: d.layer.to_string().into_bytes(),
            value: i64::from(d.layer),
        },
        start: time_of(d.start_ms),
        end: time_of(d.end_ms),
        style: d.style.as_bytes().to_vec(),
        actor: d.actor.as_bytes().to_vec(),
        margin_left: IntField {
            lexeme: d.margin_l.to_string().into_bytes(),
            value: i64::from(d.margin_l),
        },
        margin_right: IntField {
            lexeme: d.margin_r.to_string().into_bytes(),
            value: i64::from(d.margin_r),
        },
        margin_vertical: IntField {
            lexeme: d.margin_v.to_string().into_bytes(),
            value: i64::from(d.margin_v),
        },
        effect: d.effect.as_bytes().to_vec(),
        text: d.text.as_bytes().to_vec(),
        edited: true,
        inserted: true,
        generated_from: d.id,
        ..Line::default()
    }
}

fn contours_at(d: &NodeDrawing) -> Vec<Vec<Point>> {
    let mut contours = read_drawing(d.commands.as_bytes(), 0.25);
    if d.scale > 1 {
        let unit = 2.0_f64.powi(1 - d.scale);
        for c in &mut contours {
            for p in c {
                p.x *= unit;
                p.y *= unit;
            }
        }
    }
    contours
}

fn combined_shape(op: &str, a: &NodeDrawing, b: &NodeDrawing) -> NodeDrawing {
    let how = match op {
        "subtract" => CombineOp::Subtract,
        "intersect" => CombineOp::Intersect,
        "exclude" => CombineOp::Exclude,
        _ => CombineOp::Unite,
    };
    let ca = contours_at(a);
    let cb = contours_at(b);
    NodeDrawing {
        commands: write_drawing(&combine(&ca, &cb, how), 2),
        scale: 1,
    }
}

fn style_flag(fields: &[String], at: usize) -> bool {
    let Some(s) = fields.get(at) else {
        return false;
    };
    let v = s.trim().parse::<f64>().unwrap_or(0.0);
    v == -1.0 || v == 1.0 || v >= 700.0
}

fn glyph_style_of(s: &StyleInfo) -> GlyphStyle {
    GlyphStyle {
        family: s.fields.get(1).cloned().unwrap_or_default(),
        size: s.fontsize,
        bold: style_flag(&s.fields, 7),
        italic: style_flag(&s.fields, 8),
        underline: style_flag(&s.fields, 9),
        strike_out: style_flag(&s.fields, 10),
        scale_x: s.scale_x,
        scale_y: s.scale_y,
        spacing: s.spacing,
    }
}

struct Evaluator<'a, 'b> {
    c: &'a Compiled,
    line: &'a LaidLine,
    name: &'a str,
    seed: i64,
    line_seed: Option<u64>,
    seed_offset: u64,
    seed_scope: Option<RandomScope>,
    seed_per: String,
    lua: Option<&'a dyn LuaNodeExecutor>,
    audio: Option<&'a dyn AudioPeaksPort>,
    glyphs: Option<&'a dyn GlyphOutlinePort>,
    extents_mutex: &'a Mutex<ExtentsCache<'b>>,
    play_res_x: f64,
    play_res_y: f64,
    x_factor: f64,
    stop: Option<&'a AtomicBool>,
    lua_stopped: &'a AtomicBool,
    problems: RunProblems,
    trace: Option<&'a mut NodeValueTrace>,
    line_memo: Memo,
    timed: Vec<Unit>,
    built: Vec<BuiltLine>,
    outlines: BTreeMap<String, TextOutline>,
    active_piece_move: Option<Option<PieceMove>>,
    move_lua_paths: BTreeMap<usize, Vec<Vec<NodePoint>>>,
    piece_index: usize,
    traced: BTreeMap<String, Arc<Vec<Option<Arc<String>>>>>,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        c: &'a Compiled,
        line: &'a LaidLine,
        name: &'a str,
        seed: i64,
        lua: Option<&'a dyn LuaNodeExecutor>,
        audio: Option<&'a dyn AudioPeaksPort>,
        glyphs: Option<&'a dyn GlyphOutlinePort>,
        extents_mutex: &'a Mutex<ExtentsCache<'b>>,
        play_res_x: f64,
        play_res_y: f64,
        x_factor: f64,
        stop: Option<&'a AtomicBool>,
        lua_stopped: &'a AtomicBool,
        initial_problems: Vec<NodeEffectProblem>,
        trace: Option<&'a mut NodeValueTrace>,
    ) -> Self {
        Self {
            c,
            line,
            name,
            seed,
            line_seed: None,
            seed_offset: 0,
            seed_scope: None,
            seed_per: String::new(),
            lua,
            audio,
            glyphs,
            extents_mutex,
            play_res_x,
            play_res_y,
            x_factor,
            stop,
            lua_stopped,
            problems: RunProblems {
                out: initial_problems,
                line: line.macro_line.id,
            },
            trace,
            line_memo: vec![None; c.slots],
            timed: Vec::new(),
            built: Vec::new(),
            outlines: BTreeMap::new(),
            active_piece_move: None,
            move_lua_paths: BTreeMap::new(),
            piece_index: 0,
            traced: BTreeMap::new(),
        }
    }

    fn seed_ctx(&self) -> SeedContext<'_> {
        SeedContext {
            seed_offset: self.seed_offset,
            scope: self.seed_scope,
            per: &self.seed_per,
        }
    }

    fn unit_of(&self, e: &Element) -> &Unit {
        if let Some(ti) = e.timed {
            return &self.timed[ti];
        }
        match e.kind {
            UnitKind::Line => &self.line.line,
            UnitKind::Char => &self.line.chars[e.syl as usize][e.ch as usize],
            UnitKind::Furi => &self.line.furi[e.furi as usize],
            UnitKind::Syl => &self.line.syls[e.syl as usize],
        }
    }

    fn wired(&self, node: usize, port: &str) -> bool {
        let idx = self.c.nodes[node].in_idx(port);
        self.c.nodes[node].inputs[idx].node != UNWIRED
    }

    fn input(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> NodeValue {
        let idx = self.c.nodes[node].in_idx(port);
        let inp = &self.c.nodes[node].inputs[idx];
        if inp.node == UNWIRED {
            return inp.constant.clone();
        }
        let from_node = inp.node;
        let from_port = inp.port;
        self.value(from_node, from_port, e, memo)
    }

    fn number(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> f64 {
        match self.input(node, port, e, memo) {
            NodeValue::Number(d) => d,
            NodeValue::Bool(true) => 1.0,
            _ => 0.0,
        }
    }

    fn text_in(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> String {
        match self.input(node, port, e, memo) {
            NodeValue::Text(s) => s,
            _ => String::new(),
        }
    }

    fn point_in(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> NodePoint {
        match self.input(node, port, e, memo) {
            NodeValue::Point(p) => p,
            _ => NodePoint::default(),
        }
    }

    fn colour_in(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> NodeColour {
        match self.input(node, port, e, memo) {
            NodeValue::Colour(c) => c,
            _ => NodeColour::default(),
        }
    }

    fn tags_in(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> String {
        match self.input(node, port, e, memo) {
            NodeValue::Tags(t) => t.text,
            _ => String::new(),
        }
    }

    fn drawing_in(&mut self, node: usize, port: &str, e: &Element, memo: &mut Memo) -> NodeDrawing {
        match self.input(node, port, e, memo) {
            NodeValue::Drawing(d) => d,
            _ => NodeDrawing::default(),
        }
    }

    fn value(&mut self, node: usize, port: usize, e: &Element, memo: &mut Memo) -> NodeValue {
        let n = &self.c.nodes[node];
        let slot = n.first_slot + port;
        if n.level == Level::Element {
            if let Some(cached) = &memo[slot] {
                return cached.clone();
            }
        } else if let Some(cached) = &self.line_memo[slot] {
            return cached.clone();
        }
        let v = self.compute(node, port, e, memo);
        let n = &self.c.nodes[node];
        if n.kind != Kind::Info && n.kind != Kind::SourceTags {
            if n.level == Level::Element {
                memo[slot] = Some(v.clone());
            } else {
                self.line_memo[slot] = Some(v.clone());
            }
        }
        self.trace_value(node, port, &v);
        v
    }

    fn trace_value(&mut self, node: usize, port: usize, v: &NodeValue) {
        let n = &self.c.nodes[node];
        if let Some(trace) = self.trace.as_deref_mut()
            && port < n.ports.outputs.len()
            && !matches!(v, NodeValue::Tags(t) if t.text.contains(MOVE_SENTINEL))
        {
            trace
                .values
                .entry(n.graph.id.clone())
                .or_default()
                .entry(n.ports.outputs[port].name.clone())
                .or_insert_with(|| v.clone());
        }
    }

    fn check_expansion_budget(&mut self, node: usize, current: usize, adding: usize) -> bool {
        if current
            .checked_add(adding)
            .is_none_or(|total| total > MAX_EXPANDED_ELEMENTS)
        {
            let id = self.c.nodes[node].graph.id.clone();
            self.problems.add(
                id,
                format!("expands past the limit of {MAX_EXPANDED_ELEMENTS} elements"),
                ProblemSeverity::Error,
            );
            return false;
        }
        true
    }

    fn bounded_count(&mut self, node: usize, value: f64) -> Option<usize> {
        if !value.is_finite() || value < 0.0 || value > MAX_EXPANDED_ELEMENTS as f64 {
            let id = self.c.nodes[node].graph.id.clone();
            self.problems.add(
                id,
                format!("expands past the limit of {MAX_EXPANDED_ELEMENTS} elements"),
                ProblemSeverity::Error,
            );
            return None;
        }
        Some(value as usize)
    }

    fn expand(&mut self, node: usize) -> Vec<Element> {
        let kind = self.c.nodes[node].kind;
        if kind == Kind::ForEach {
            let n = &self.c.nodes[node];
            let mut all = Vec::new();
            if n.mode == "line" {
                all.push(Element::new(UnitKind::Line, 0, -1, -1));
            } else if n.mode == "furi" {
                for (f, fu) in self.line.furi.iter().enumerate() {
                    if !n.flag || !fu.blank {
                        let syl = if fu.i > 0.0 { fu.i as i32 } else { 0 };
                        all.push(Element::new(UnitKind::Furi, syl, -1, f as i32));
                    }
                }
            } else {
                for s in 1..self.line.syls.len() {
                    if n.flag && self.line.syls[s].blank {
                        continue;
                    }
                    if n.mode == "syl" {
                        all.push(Element::new(UnitKind::Syl, s as i32, -1, -1));
                        continue;
                    }
                    if s < self.line.chars.len() {
                        for (ch, cu) in self.line.chars[s].iter().enumerate() {
                            if !n.flag || !cu.blank {
                                all.push(Element::new(UnitKind::Char, s as i32, ch as i32, -1));
                            }
                        }
                    }
                }
            }
            if all.len() > MAX_EXPANDED_ELEMENTS {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(
                    id,
                    format!("expands past the limit of {MAX_EXPANDED_ELEMENTS} elements"),
                    ProblemSeverity::Error,
                );
                return Vec::new();
            }
            let total = all.len() as i32;
            for (i, elem) in all.iter_mut().enumerate() {
                elem.index = (i + 1) as i32;
                elem.count = total;
                elem.keep_tags = n.keep_tags;
            }
            return all;
        }
        if kind == Kind::Build {
            return self.build(node);
        }
        let parent_idx = self.c.nodes[node].in_idx("units");
        let parent = self.c.nodes[node].inputs[parent_idx].node;
        let parents = self.expand(parent);
        let mut out = Vec::new();
        for p in parents {
            match kind {
                Kind::InlineFx => {
                    if self.inline_fx_of(&p) == self.c.nodes[node].text {
                        out.push(p);
                    }
                }
                Kind::Highlights => {
                    if !self.highlights(node, &p, &mut out) {
                        return Vec::new();
                    }
                }
                Kind::Repeat => {
                    let mut memo = vec![None; self.c.slots];
                    let count = self.number(node, "count", &p, &mut memo);
                    if !count.is_finite() {
                        continue;
                    }
                    if count <= 0.0 {
                        continue;
                    }
                    let Some(times) = self.bounded_count(node, count) else {
                        return Vec::new();
                    };
                    if !self.check_expansion_budget(node, out.len(), times) {
                        return Vec::new();
                    }
                    let times_i32 = times as i32;
                    for j in 1..=times_i32 {
                        let mut e = p.clone();
                        e.loops.push(Loop::at(node, j, times_i32));
                        out.push(e);
                    }
                }
                Kind::ClipGradient => {
                    let mut memo = vec![None; self.c.slots];
                    if !self.strips(node, &p, &mut memo, &mut out) {
                        return Vec::new();
                    }
                }
                Kind::Array => {
                    let mut memo = vec![None; self.c.slots];
                    if !self.copies(node, &p, &mut memo, &mut out) {
                        return Vec::new();
                    }
                }
                Kind::Particles => {
                    let mut memo = vec![None; self.c.slots];
                    if !self.particles(node, &p, &mut memo, &mut out) {
                        return Vec::new();
                    }
                }
                Kind::TextureLevels => {
                    let mut memo = vec![None; self.c.slots];
                    if !self.texture_levels(node, &p, &mut memo, &mut out) {
                        return Vec::new();
                    }
                }
                _ => {
                    let mut memo = vec![None; self.c.slots];
                    let line_start = self.line.macro_line.start_ms as f64;
                    let (u_rel_start, u_rel_end) = {
                        let u = self.unit_of(&p);
                        (u.rel_start, u.rel_end)
                    };
                    let start = if self.wired(node, "start") || self.c.nodes[node].start.is_some() {
                        self.number(node, "start", &p, &mut memo)
                    } else {
                        line_start + u_rel_start
                    };
                    let end = if self.wired(node, "end") || self.c.nodes[node].end.is_some() {
                        self.number(node, "end", &p, &mut memo)
                    } else {
                        line_start + u_rel_end
                    };
                    let step = self.number(node, "step", &p, &mut memo);
                    if !step.is_finite() || step < 1.0 || !start.is_finite() || !end.is_finite() {
                        let id = self.c.nodes[node].graph.id.clone();
                        self.problems.add(
                            id,
                            "has a step below 1 ms or a time that is not a number",
                            ProblemSeverity::Error,
                        );
                        continue;
                    }
                    let raw_count = if end > start {
                        ((end - start) / step).ceil()
                    } else {
                        0.0
                    };
                    let Some(count) = self.bounded_count(node, raw_count) else {
                        return Vec::new();
                    };
                    if !self.check_expansion_budget(node, out.len(), count) {
                        return Vec::new();
                    }
                    let count_i32 = count as i32;
                    for k in 0..count_i32 {
                        let mut e = p.clone();
                        let mut l = Loop::at(node, k + 1, count_i32);
                        l.start = start + f64::from(k) * step;
                        l.end = (start + f64::from(k + 1) * step).min(end);
                        e.loops.push(l);
                        out.push(e);
                    }
                }
            }
        }
        out
    }

    fn inline_fx_of(&self, e: &Element) -> &str {
        if e.kind == UnitKind::Furi {
            return self
                .line
                .kara_furi
                .get(e.furi as usize)
                .map_or("", |f| f.inline_fx.as_str());
        }
        if e.kind == UnitKind::Line {
            return "";
        }
        self.line
            .kara_syllables
            .get(e.syl as usize)
            .map_or("", |s| s.inline_fx.as_str())
    }

    fn highlights(&mut self, node: usize, p: &Element, out: &mut Vec<Element>) -> bool {
        let skip_blank = self.c.nodes[node].flag;
        let u_clone = self.unit_of(p).clone();
        let syllable = matches!(p.kind, UnitKind::Syl | UnitKind::Char);
        let is_blank = |dur: f64| {
            if self.line.kara_ok {
                u_clone.blank
            } else {
                dur <= 0.0
            }
        };
        if !syllable || (p.syl as usize) >= self.line.kara_syllables.len() {
            if skip_blank && is_blank(u_clone.duration) {
                return true;
            }
            if !self.check_expansion_budget(node, out.len(), 1) {
                return false;
            }
            let mut e = p.clone();
            e.loops.push(Loop::at(node, 1, 1));
            out.push(e);
            return true;
        }
        let all_len = self.line.kara_syllables[p.syl as usize].highlights.len();
        let count = all_len as i32;
        for k in 0..all_len {
            let h = self.line.kara_syllables[p.syl as usize].highlights[k];
            if skip_blank && is_blank(h.duration) {
                continue;
            }
            if !self.check_expansion_budget(node, out.len(), 1) {
                return false;
            }
            let mut t = u_clone.clone();
            t.start = h.start;
            t.rel_start = h.start;
            t.end = h.end;
            t.rel_end = h.end;
            t.duration = h.duration;
            t.kdur = h.duration / 10.0;
            t.mid = h.start + h.duration / 2.0;
            t.blank = u_clone.blank || (!self.line.kara_ok && h.duration <= 0.0);
            let ti = self.timed.len();
            self.timed.push(t);
            let mut e = p.clone();
            e.timed = Some(ti);
            e.loops.push(Loop::at(node, (k + 1) as i32, count));
            out.push(e);
        }
        true
    }

    fn strips(
        &mut self,
        node: usize,
        p: &Element,
        memo: &mut Memo,
        out: &mut Vec<Element>,
    ) -> bool {
        let strips = self.number(node, "strips", p, memo);
        let pad = self.number(node, "padding", p, memo);
        if !strips.is_finite() || strips < 1.0 || !pad.is_finite() {
            let id = self.c.nodes[node].graph.id.clone();
            self.problems.add(
                id,
                "has fewer than 1 strip or a padding that is not a number",
                ProblemSeverity::Error,
            );
            return true;
        }
        let Some(count_usize) = self.bounded_count(node, strips) else {
            return false;
        };
        if !self.check_expansion_budget(node, out.len(), count_usize) {
            return false;
        }
        let u = self.unit_of(p);
        let left = (u.left - pad).floor();
        let right = (u.right + pad).ceil();
        let top = (u.top - pad).floor();
        let bottom = (u.bottom + pad).ceil();
        let across = self.c.nodes[node].mode != "down";
        let (lo, hi) = if across { (left, right) } else { (top, bottom) };
        let count = count_usize as i32;
        let edge = |k: i32| (lo + (hi - lo) * f64::from(k) / f64::from(count) + 0.5).floor();
        for k in 0..count {
            let mut e = p.clone();
            let mut l = Loop::at(node, k + 1, count);
            if across {
                l.from = NodePoint { x: edge(k), y: top };
                l.to = NodePoint {
                    x: edge(k + 1),
                    y: bottom,
                };
            } else {
                l.from = NodePoint {
                    x: left,
                    y: edge(k),
                };
                l.to = NodePoint {
                    x: right,
                    y: edge(k + 1),
                };
            }
            l.value = if count > 1 {
                f64::from(k) / f64::from(count - 1)
            } else {
                0.0
            };
            e.loops.push(l);
            out.push(e);
        }
        true
    }

    fn copies(
        &mut self,
        node: usize,
        p: &Element,
        memo: &mut Memo,
        out: &mut Vec<Element>,
    ) -> bool {
        let relative = self.c.nodes[node].relative;
        let mode = self.c.nodes[node].mode.clone();
        let (rot, cos_r, sin_r, scale_factor) = if relative {
            let rot = self.number(node, "rotation", p, memo);
            let sc = self.number(node, "scale", p, memo);
            if !rot.is_finite() || !sc.is_finite() {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(
                    id,
                    "has a rotation or scale that is not a number",
                    ProblemSeverity::Error,
                );
                return true;
            }
            let rad = rot * PI / 180.0;
            (rot, rad.exact_cos(), rad.exact_sin(), sc / 100.0)
        } else {
            (0.0, 1.0, 0.0, 1.0)
        };

        let base_len = out.len();
        let mut push_copy = |index: i32, count: i32, mut offset: NodePoint, mut angle: f64| {
            if relative {
                offset = NodePoint {
                    x: to_thousandths((offset.x * cos_r + offset.y * sin_r) * scale_factor),
                    y: to_thousandths((-offset.x * sin_r + offset.y * cos_r) * scale_factor),
                };
                angle = to_thousandths(angle + rot);
            }
            let mut e = p.clone();
            let mut l = Loop::at(node, index, count);
            l.from = offset;
            l.value = angle;
            e.loops.push(l);
            out.push(e);
        };

        if mode == "grid" {
            let (columns_f, rows_f, dx, dy) = {
                let g = &self.c.nodes[node].graph;
                let columns_f = node_field(g, "columns").as_f64().unwrap_or(1.0);
                let rows_f = node_field(g, "rows").as_f64().unwrap_or(1.0);
                let spacing = node_field(g, "spacing");
                let dx = spacing
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let dy = spacing
                    .as_array()
                    .and_then(|a| a.get(1))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                (columns_f, rows_f, dx, dy)
            };
            if !columns_f.is_finite() || !rows_f.is_finite() || columns_f < 1.0 || rows_f < 1.0 {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems
                    .add(id, "has fewer than 1 copy", ProblemSeverity::Error);
                return true;
            }
            let (Some(columns), Some(rows)) = (
                self.bounded_count(node, columns_f),
                self.bounded_count(node, rows_f),
            ) else {
                return false;
            };
            let Some(total) = columns.checked_mul(rows) else {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(
                    id,
                    format!("expands past the limit of {MAX_EXPANDED_ELEMENTS} elements"),
                    ProblemSeverity::Error,
                );
                return false;
            };
            if !self.check_expansion_budget(node, base_len, total) {
                return false;
            }
            let cols_i32 = columns as i32;
            let rows_i32 = rows as i32;
            let total_i32 = total as i32;
            for r in 0..rows_i32 {
                for c in 0..cols_i32 {
                    push_copy(
                        r * cols_i32 + c + 1,
                        total_i32,
                        NodePoint {
                            x: to_thousandths((f64::from(c) - f64::from(cols_i32 - 1) / 2.0) * dx),
                            y: to_thousandths((f64::from(r) - f64::from(rows_i32 - 1) / 2.0) * dy),
                        },
                        0.0,
                    );
                }
            }
            return true;
        }

        let wanted = self.number(node, "count", p, memo);
        if !wanted.is_finite() || wanted < 1.0 {
            let id = self.c.nodes[node].graph.id.clone();
            self.problems
                .add(id, "has fewer than 1 copy", ProblemSeverity::Error);
            return true;
        }
        let Some(count_usize) = self.bounded_count(node, wanted) else {
            return false;
        };
        if !self.check_expansion_budget(node, base_len, count_usize) {
            return false;
        }
        let count = count_usize as i32;
        if mode == "circle" {
            let radius = self.number(node, "radius", p, memo);
            let first = node_field(&self.c.nodes[node].graph, "start_angle")
                .as_f64()
                .unwrap_or(0.0);
            for k in 0..count {
                let degrees = first + 360.0 * f64::from(k) / f64::from(count);
                let rad = degrees * PI / 180.0;
                push_copy(
                    k + 1,
                    count,
                    NodePoint {
                        x: to_thousandths(radius * rad.exact_cos()),
                        y: to_thousandths(-radius * rad.exact_sin()),
                    },
                    to_thousandths(degrees),
                );
            }
            return true;
        }

        let path_drawing = self.drawing_in(node, "path", p, memo);
        match path_stops(&path_drawing, count_usize) {
            Ok(stops) => {
                for (k, stop) in stops.into_iter().enumerate() {
                    push_copy((k + 1) as i32, count, stop.at, stop.angle);
                }
            }
            Err(msg) => {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(id, msg, ProblemSeverity::Error);
            }
        }
        true
    }

    fn particles(
        &mut self,
        node: usize,
        p: &Element,
        memo: &mut Memo,
        out: &mut Vec<Element>,
    ) -> bool {
        let wanted = self.number(node, "count", p, memo);
        let width = self.number(node, "width", p, memo);
        let height = self.number(node, "height", p, memo);
        if !wanted.is_finite() || wanted < 0.0 || !width.is_finite() || !height.is_finite() {
            let id = self.c.nodes[node].graph.id.clone();
            self.problems.add(
                id,
                "has a count, width or height that is not a number",
                ProblemSeverity::Error,
            );
            return true;
        }
        let Some(count_usize) = self.bounded_count(node, wanted) else {
            return false;
        };
        if !self.check_expansion_budget(node, out.len(), count_usize) {
            return false;
        }
        let count = count_usize as i32;
        let scope_name = self.c.nodes[node].text.clone();
        let mode = self.c.nodes[node].mode.clone();
        let base = self.seeded(node, p, &scope_name);
        for k in 0..count {
            let h = random::mix(base, (k + 1) as u64);
            let a = random::unit_draw(random::mix(h, 1));
            let b = random::unit_draw(random::mix(h, 2));
            let at = if mode == "ellipse" {
                let r = a.sqrt();
                let turn = 2.0 * PI * b;
                NodePoint {
                    x: width / 2.0 * r * turn.exact_cos(),
                    y: height / 2.0 * r * turn.exact_sin(),
                }
            } else {
                NodePoint {
                    x: (a - 0.5) * width,
                    y: (b - 0.5) * height,
                }
            };
            let mut e = p.clone();
            let mut l = Loop::at(node, k + 1, count);
            l.from = NodePoint {
                x: to_thousandths(at.x),
                y: to_thousandths(at.y),
            };
            l.value = random::unit_draw(random::mix(h, 3));
            e.loops.push(l);
            out.push(e);
        }
        true
    }

    fn texture_in(&mut self, node: usize, e: &Element, memo: &mut Memo) -> Option<Texture> {
        self.texture_from(node, "texture", e, memo)
    }

    fn texture_from(
        &mut self,
        node: usize,
        port: &str,
        e: &Element,
        memo: &mut Memo,
    ) -> Option<Texture> {
        let src = self.c.nodes[node].inputs[self.c.nodes[node].in_idx(port)].node;
        if src == UNWIRED {
            return None;
        }
        let texture = self.texture_of(src, e, memo)?;
        if self.wants_look(src) {
            let region = self.line_region(0.0);
            self.keep_look(src, textures::look(&texture, region, grey));
        }
        Some(texture)
    }

    fn texture_of(&mut self, src: usize, e: &Element, memo: &mut Memo) -> Option<Texture> {
        let fields = match self.c.nodes[src].texture.clone()? {
            TextureRecipe::Mix(op) => {
                return Some(Texture::Mix {
                    op,
                    amount: self.number(src, "amount", e, memo),
                    a: Box::new(self.texture_from(src, "a", e, memo)?),
                    b: Box::new(self.texture_from(src, "b", e, memo)?),
                });
            }
            TextureRecipe::Adjust { low, high, invert } => {
                return Some(Texture::Adjust {
                    low,
                    high,
                    invert,
                    input: Box::new(self.texture_in(src, e, memo)?),
                });
            }
            TextureRecipe::Source(fields) => fields,
        };
        let offset = self.point_in(src, "offset", e, memo);
        let time = if matches!(fields, TextureFields::Noise { .. }) {
            self.number(src, "time", e, memo)
        } else {
            0.0
        };
        let seed = if fields.seeded() {
            let scope = self.c.nodes[src].text.clone();
            self.seeded(src, e, &scope)
        } else {
            0
        };
        let mut origin = Pt {
            x: offset.x,
            y: offset.y,
        };
        if fields.unit_space() {
            let u = self.unit_of(e);
            origin.x += u.left;
            origin.y += u.top;
        }
        Some(Texture::Source {
            fields,
            seed,
            time,
            origin,
        })
    }

    fn texture_region(&self, node: usize, e: &Element, pad: f64) -> Rect {
        if self.c.nodes[node].mode == "frame" {
            return Rect {
                left: 0.0,
                top: 0.0,
                right: self.play_res_x,
                bottom: self.play_res_y,
            };
        }
        if self.c.nodes[node].mode == "unit" {
            region_of(self.unit_of(e), pad)
        } else {
            self.line_region(pad)
        }
    }

    fn line_region(&self, pad: f64) -> Rect {
        region_of(&self.line.line, pad)
    }

    fn wants_look(&self, node: usize) -> bool {
        let id = &self.c.nodes[node].graph.id;
        self.trace
            .as_ref()
            .is_some_and(|trace| !trace.textures.contains_key(id))
    }

    fn keep_look(&mut self, node: usize, look: TextureLook) {
        let id = self.c.nodes[node].graph.id.clone();
        if let Some(trace) = self.trace.as_deref_mut() {
            trace.textures.insert(id, look);
        }
    }

    /// The node that made the longest traced drawing of a Line of `size` bytes, if such drawings are most of it.
    fn drawing_maker(&self, e: &Element, memo: &Memo, size: usize) -> Option<usize> {
        let levels = e.loops.iter().filter_map(|l| {
            let is_levels = self.c.nodes[l.node].kind == Kind::TextureLevels;
            is_levels.then(|| (l.drawing.as_ref().map_or(0, |d| d.len()), l.node))
        });
        let traces = self.c.nodes.iter().enumerate().filter_map(|(at, n)| {
            let slots = if n.level == Level::Element {
                memo
            } else {
                &self.line_memo
            };
            match &slots[n.first_slot] {
                Some(NodeValue::Drawing(d)) if n.kind == Kind::Trace => {
                    Some((d.commands.len(), at))
                }
                _ => None,
            }
        });
        let drawings: Vec<(usize, usize)> = levels.chain(traces).collect();
        let traced: usize = drawings.iter().map(|&(bytes, _)| bytes).sum();
        let as_shape_and_clip = 2 * traced;
        let (_, node) = drawings.into_iter().max_by_key(|&(bytes, _)| bytes)?;
        (2 * as_shape_and_clip > size).then_some(node)
    }

    fn texture_levels(
        &mut self,
        node: usize,
        p: &Element,
        memo: &mut Memo,
        out: &mut Vec<Element>,
    ) -> bool {
        let id = self.c.nodes[node].graph.id.clone();
        let pad = self.number(node, "padding", p, memo);
        if !pad.is_finite() {
            self.problems.add(
                id,
                "has a padding that is not a number",
                ProblemSeverity::Error,
            );
            return true;
        }
        let Some(texture) = self.texture_in(node, p, memo) else {
            self.problems
                .add(id, "needs a texture wired in", ProblemSeverity::Error);
            return true;
        };
        let Some(options) = self.c.nodes[node].trace else {
            return true;
        };
        let region = self.texture_region(node, p, pad);
        let key = format!("{node}|{region:?}|{texture:?}");
        let levels = if let Some(hit) = self.traced.get(&key) {
            hit.clone()
        } else {
            match textures::trace_levels(&texture, region, &options) {
                Ok(levels) => {
                    let levels = Arc::new(levels.into_iter().map(|d| d.map(Arc::new)).collect());
                    self.traced.insert(key, Arc::clone(&levels));
                    levels
                }
                Err(refusal) => {
                    self.problems
                        .add(id, refusal_reason(refusal), ProblemSeverity::Error);
                    return false;
                }
            }
        };
        if self.wants_look(node) {
            let shown = levels.len();
            let colours = &self.c.nodes[node].list;
            let steps: Vec<[u8; 3]> = (0..shown)
                .map(|k| rgb_of(gradient_at(colours, k as f64 / (shown - 1).max(1) as f64)))
                .collect();
            let shade = |v| steps[textures::level_of(v, shown) - 1];
            let mut look = textures::look(&texture, region, shade);
            look.drawing_bytes = levels.iter().flatten().map(|d| d.len()).max();
            self.keep_look(node, look);
        }
        let filled = levels.iter().filter(|d| d.is_some()).count();
        if !self.check_expansion_budget(node, out.len(), filled) {
            return false;
        }
        let count = levels.len() as i32;
        for (k, d) in levels.iter().enumerate() {
            let Some(d) = d else { continue };
            let mut e = p.clone();
            let mut l = Loop::at(node, k as i32 + 1, count);
            l.value = k as f64 / (count - 1).max(1) as f64;
            l.drawing = Some(Arc::clone(d));
            e.loops.push(l);
            out.push(e);
        }
        true
    }

    fn trace(&mut self, node: usize, e: &Element, memo: &mut Memo) -> NodeDrawing {
        let id = self.c.nodes[node].graph.id.clone();
        let Some(options) = self.c.nodes[node].trace else {
            return NodeDrawing::default();
        };
        let empty = NodeDrawing {
            commands: String::new(),
            scale: options.scale,
        };
        let Some(texture) = self.texture_in(node, e, memo) else {
            self.problems
                .add(id, "needs a texture wired in", ProblemSeverity::Error);
            return empty;
        };
        let thr = self.number(node, "threshold", e, memo);
        let region = self.texture_region(node, e, self.c.nodes[node].number);
        if self.wants_look(node) {
            let shade = |v| if v >= thr { [255; 3] } else { [48; 3] };
            self.keep_look(node, textures::look(&texture, region, shade));
        }
        let key = format!("{node}|{region:?}|{thr:?}|{texture:?}");
        let drawing = if let Some(hit) = self.traced.get(&key) {
            hit.first().cloned().flatten()
        } else {
            match textures::trace_above(&texture, region, thr, &options) {
                Ok(d) => {
                    let d = d.map(Arc::new);
                    self.traced.insert(key, Arc::new(vec![d.clone()]));
                    d
                }
                Err(refusal) => {
                    self.problems
                        .add(id, refusal_reason(refusal), ProblemSeverity::Error);
                    return empty;
                }
            }
        };
        NodeDrawing {
            commands: drawing.as_deref().cloned().unwrap_or_default(),
            scale: options.scale,
        }
    }

    fn seeded(&self, node: usize, e: &Element, scope_name: &str) -> u64 {
        let n = &self.c.nodes[node];
        let base_scope = random::scope_named(scope_name).unwrap_or(RandomScope::Element);
        let ctx = self.seed_ctx();
        let scope = effective_scope(base_scope, &ctx);
        let loops: Vec<(i32, i32)> = if scope == RandomScope::Element {
            e.loops.iter().map(|l| (l.node as i32, l.index)).collect()
        } else {
            Vec::new()
        };
        let place = RandomPlace {
            line_start_ms: self.line.macro_line.start_ms,
            line_text: &self.line.macro_line.text,
            kind: e.kind as i32,
            syl: e.syl,
            ch: e.ch,
            furi: e.furi,
            loops: &loops,
            line_seed: self.line_seed,
        };
        random::seed(
            scope,
            &place,
            effective_graph_seed(self.seed, &ctx),
            n.number as i32,
            &n.graph.id,
        )
    }

    fn loop_output(&self, node: usize, l: &Loop, name: &str, e: &Element) -> NodeValue {
        if name == "index" {
            return NodeValue::Number(f64::from(l.index));
        }
        if name == "count" {
            return NodeValue::Number(f64::from(l.count));
        }
        let n = &self.c.nodes[node];
        match n.kind {
            Kind::ClipGradient => {
                if name == "progress" {
                    return NodeValue::Number(l.value);
                }
                if name == "clip" {
                    return NodeValue::Tags(NodeTags {
                        text: format!(
                            "\\clip({},{},{},{})",
                            format_tag_value("clip", l.from.x, n.precision),
                            format_tag_value("clip", l.from.y, n.precision),
                            format_tag_value("clip", l.to.x, n.precision),
                            format_tag_value("clip", l.to.y, n.precision),
                        ),
                    });
                }
                if name == "colour" {
                    return NodeValue::Colour(gradient_at(&n.list, l.value));
                }
                return NodeValue::Point(if name == "from" { l.from } else { l.to });
            }
            Kind::TextureLevels => {
                if name == "progress" {
                    return NodeValue::Number(l.value);
                }
                if name == "colour" {
                    return NodeValue::Colour(gradient_at(&n.list, l.value));
                }
                let drawing = NodeDrawing {
                    commands: l.drawing.as_deref().cloned().unwrap_or_default(),
                    scale: n.trace.map_or(1, |t| t.scale),
                };
                if name == "clip" {
                    return NodeValue::Tags(NodeTags {
                        text: clip_tag_of("clip", &drawing),
                    });
                }
                return NodeValue::Drawing(drawing);
            }
            Kind::Array | Kind::Particles => {
                if name == "offset" {
                    return NodeValue::Point(l.from);
                }
                if name == "position" {
                    let u = self.unit_of(e);
                    return NodeValue::Point(NodePoint {
                        x: u.x + l.from.x,
                        y: u.y + l.from.y,
                    });
                }
                return NodeValue::Number(l.value);
            }
            _ => {}
        }
        if name == "start" {
            return NodeValue::Number(l.start);
        }
        if name == "end" {
            return NodeValue::Number(l.end);
        }
        NodeValue::Number(if l.count > 1 {
            f64::from(l.index - 1) / f64::from(l.count - 1)
        } else {
            0.0
        })
    }

    fn info(&self, port: &str, e: &Element) -> NodeValue {
        let u = self.unit_of(e);
        let l = &self.line.line;
        let s = &self.line.style;
        match port {
            "text" => NodeValue::Text(u.text.clone()),
            "i" => NodeValue::Number(u.i),
            "n" => NodeValue::Number(f64::from(self.line.syln)),
            "start" => NodeValue::Number(u.start),
            "end" => NodeValue::Number(u.end),
            "duration" => NodeValue::Number(u.duration),
            "kdur" => NodeValue::Number(u.kdur),
            "mid" => NodeValue::Number(u.mid),
            "left" => NodeValue::Number(u.left),
            "center" => NodeValue::Number(u.center),
            "right" => NodeValue::Number(u.right),
            "width" => NodeValue::Number(u.width),
            "top" => NodeValue::Number(u.top),
            "middle" => NodeValue::Number(u.middle),
            "bottom" => NodeValue::Number(u.bottom),
            "height" => NodeValue::Number(u.height),
            "x" => NodeValue::Number(u.x),
            "y" => NodeValue::Number(u.y),
            "position" => NodeValue::Point(NodePoint { x: u.x, y: u.y }),
            "layer" => NodeValue::Number(f64::from(self.line.macro_line.layer)),
            "line_index" => NodeValue::Number(self.line.li),
            "line_start" => NodeValue::Number(l.start),
            "line_end" => NodeValue::Number(l.end),
            "line_duration" => NodeValue::Number(l.duration),
            "line_left" => NodeValue::Number(l.left),
            "line_center" => NodeValue::Number(l.center),
            "line_right" => NodeValue::Number(l.right),
            "line_width" => NodeValue::Number(l.width),
            "line_top" => NodeValue::Number(l.top),
            "line_middle" => NodeValue::Number(l.middle),
            "line_bottom" => NodeValue::Number(l.bottom),
            "line_height" => NodeValue::Number(l.height),
            "style_fontsize" => NodeValue::Number(s.fontsize),
            "style_scale_x" => NodeValue::Number(s.scale_x),
            "style_scale_y" => NodeValue::Number(s.scale_y),
            "style_spacing" => NodeValue::Number(s.spacing),
            "style_angle" => NodeValue::Number(s.angle),
            "style_outline" => NodeValue::Number(s.outline),
            "style_shadow" => NodeValue::Number(s.shadow),
            "style_alignment" => NodeValue::Number(f64::from(s.align)),
            "style_primary" => NodeValue::Colour(node_colour(s.primary)),
            "style_secondary" => NodeValue::Colour(node_colour(s.secondary)),
            "style_outline_colour" => NodeValue::Colour(node_colour(s.outline_colour)),
            "style_back" => NodeValue::Colour(node_colour(s.back)),
            "line_alignment" => NodeValue::Number(f64::from(line_alignment(self.line, s))),
            _ => NodeValue::Number(0.0),
        }
    }

    fn source_tags_of(&self, e: &Element) -> String {
        let unit = match e.kind {
            UnitKind::Line => SourceUnit::Line,
            UnitKind::Char => SourceUnit::Char,
            UnitKind::Furi => SourceUnit::Furi,
            UnitKind::Syl => SourceUnit::Syl,
        };
        let syl_raw = if e.syl >= 0 && (e.syl as usize) < self.line.syls.len() {
            self.line.syls[e.syl as usize].raw.as_str()
        } else {
            ""
        };
        let mut char_offset = 0usize;
        if e.kind == UnitKind::Char && e.syl >= 0 && (e.syl as usize) < self.line.chars.len() {
            let chars = &self.line.chars[e.syl as usize];
            for c in chars.iter().take(e.ch.max(0) as usize) {
                char_offset += c.text.len();
            }
        }
        unit_source_tags(
            &self.line.macro_line.text,
            unit,
            e.syl,
            syl_raw,
            char_offset,
        )
    }

    fn source_tag(&self, port: &str, e: &Element) -> NodeValue {
        let u = self.unit_of(e);
        let tags = self.source_tags_of(e);
        let v = read_source_tags(&tags, &self.line.style, u.x, u.y);
        match port {
            "position" => NodeValue::Point(v.position),
            "origin" => NodeValue::Point(v.origin),
            "primary" => NodeValue::Colour(v.primary),
            "secondary" => NodeValue::Colour(v.secondary),
            "outline" => NodeValue::Colour(v.outline),
            "back" => NodeValue::Colour(v.back),
            "primary_alpha" => NodeValue::Number(v.primary_alpha),
            "secondary_alpha" => NodeValue::Number(v.secondary_alpha),
            "outline_alpha" => NodeValue::Number(v.outline_alpha),
            "back_alpha" => NodeValue::Number(v.back_alpha),
            "size" => NodeValue::Number(v.size),
            "scale_x" => NodeValue::Number(v.scale_x),
            "scale_y" => NodeValue::Number(v.scale_y),
            "rotation" => NodeValue::Number(v.rotation),
            "alignment" => NodeValue::Number(v.alignment),
            _ => NodeValue::Bool(v.has_position),
        }
    }

    fn join(&mut self, node: usize) -> NodeValue {
        let units_idx = self.c.nodes[node].in_idx("units");
        let parent = self.c.nodes[node].inputs[units_idx].node;
        let subs = self.expand(parent);
        let mode = self.c.nodes[node].mode.clone();
        let text_wired = self.wired(node, "text");
        let mut out = String::new();
        for sub in subs {
            let mut memo = vec![None; self.c.slots];
            let mut tags = self.tags_in(node, "tags", &sub, &mut memo);
            if sub.keep_tags {
                tags = merge_source_and_graph_tags(&self.source_tags_of(&sub), &tags);
            }
            if !tags.is_empty() {
                out.push('{');
                out.push_str(&tags);
                out.push('}');
            }
            if text_wired {
                out.push_str(&self.text_in(node, "text", &sub, &mut memo));
            } else if mode != "none" {
                let u = self.unit_of(&sub);
                out.push_str(if mode == "raw" { &u.raw } else { &u.text });
            }
        }
        NodeValue::Text(out)
    }

    fn build(&mut self, node: usize) -> Vec<Element> {
        let prev_offset = self.seed_offset;
        let prev_scope = self.seed_scope;
        let prev_per = self.seed_per.clone();
        let prev_memo = std::mem::replace(&mut self.line_memo, vec![None; self.c.slots]);
        let prev_active_move = self.active_piece_move.take();
        let prev_move_paths = std::mem::take(&mut self.move_lua_paths);
        let prev_piece_index = self.piece_index;

        let build_scope =
            random::scope_named(&self.c.nodes[node].text).unwrap_or(RandomScope::Element);
        self.seed_offset = prev_offset.wrapping_add((self.c.nodes[node].number as i64) as u64);
        self.seed_scope = Some(build_scope);
        self.seed_per = self.c.nodes[node].mode.clone();

        let result = self.build_inner(node);

        self.seed_offset = prev_offset;
        self.seed_scope = prev_scope;
        self.seed_per = prev_per;
        self.line_memo = prev_memo;
        self.active_piece_move = prev_active_move;
        self.move_lua_paths = prev_move_paths;
        self.piece_index = prev_piece_index;
        result
    }

    fn build_inner(&mut self, node: usize) -> Vec<Element> {
        let units_idx = self.c.nodes[node].in_idx("units");
        let parent = self.c.nodes[node].inputs[units_idx].node;
        let pieces = self.expand(parent);
        if pieces.is_empty() {
            return Vec::new();
        }
        let line_start = self.line.macro_line.start_ms as f64;
        let mut timings = Vec::with_capacity(pieces.len());
        for p in &pieces {
            let mut s = 0.0;
            let mut e = 0.0;
            let mut from_frames = false;
            for l in p.loops.iter().rev() {
                if self.c.nodes[l.node].kind == Kind::Frames {
                    s = l.start;
                    e = l.end;
                    from_frames = true;
                    break;
                }
            }
            if !from_frames {
                let u = self.unit_of(p);
                s = line_start + u.rel_start;
                e = line_start + u.rel_end;
            }
            timings.push(PieceTiming {
                unit: UnitKey {
                    kind: p.kind as i32,
                    syl: p.syl,
                    ch: p.ch,
                    furi: p.furi,
                },
                start_ms: s,
                end_ms: e,
            });
        }

        let per = self.c.nodes[node].mode.clone();
        let groups = group_pieces(&timings, &per);
        let build_lua = self.c.build_lua.get(&node).cloned().unwrap_or_default();
        let build_move_lua = self
            .c
            .build_move_lua
            .get(&node)
            .cloned()
            .unwrap_or_default();
        let text_wired = self.wired(node, "text");
        let drawing_wired = self.wired(node, "drawing");
        let mut out = Vec::with_capacity(groups.len());

        for g in groups {
            if !g.valid {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(
                    id,
                    "got a piece time that is not a number",
                    ProblemSeverity::Error,
                );
                continue;
            }
            let mut group_elems = Vec::with_capacity(g.pieces.len());
            for (k, &pi) in g.pieces.iter().enumerate() {
                let mut pe = pieces[pi].clone();
                pe.piece_owner = node;
                pe.piece_span = Some(g.offsets[k]);
                group_elems.push(pe);
            }
            let mut memos = vec![vec![None; self.c.slots]; group_elems.len()];
            for &lua_node in &build_lua {
                if !self.lua_batch(lua_node, &group_elems, &mut memos) {
                    return Vec::new();
                }
            }

            self.move_lua_paths.clear();
            for &move_node in &build_move_lua {
                let mut lua_pieces = Vec::with_capacity(group_elems.len());
                let timed = self.c.nodes[move_node].flag;
                for (k, pe) in group_elems.iter().enumerate() {
                    let t_start = if timed {
                        self.number(move_node, "t1", pe, &mut memos[k])
                    } else {
                        pe.piece_span.map_or(0.0, |s| s.0)
                    };
                    let t_end = if timed {
                        self.number(move_node, "t2", pe, &mut memos[k])
                    } else {
                        pe.piece_span.map_or(0.0, |s| s.1)
                    };
                    let unit_values = MOVE_UNIT_FIELDS
                        .iter()
                        .map(|&(fname, _)| self.info(fname, pe))
                        .collect();
                    lua_pieces.push(MoveLuaPiece {
                        index: (k + 1) as f64,
                        count: group_elems.len() as f64,
                        t_start,
                        t_end,
                        unit_values,
                    });
                }
                let mn_id = self.c.nodes[move_node].graph.id.clone();
                let mn_expr = self.c.nodes[move_node].text.clone();
                let mut stops = false;
                let res =
                    eval_move_path_expression(self.lua, &mn_id, &mn_expr, &lua_pieces, &mut stops);
                match res {
                    Ok(paths) => {
                        self.move_lua_paths.insert(move_node, paths);
                    }
                    Err(err) => {
                        if stops {
                            self.lua_stopped.store(true, Ordering::SeqCst);
                        }
                        self.problems.add(mn_id, err, ProblemSeverity::Error);
                        if stops {
                            return Vec::new();
                        }
                    }
                }
            }

            let mut built = BuiltLine {
                start_ms: g.start_ms,
                end_ms: g.end_ms,
                pieces: Vec::with_capacity(group_elems.len()),
                has_piece_moves: false,
            };
            for (k, pe) in group_elems.iter().enumerate() {
                let mut bp = BuiltPiece::default();
                self.piece_index = k;
                self.active_piece_move = Some(None);
                bp.tags = self.tags_in(node, "tags", pe, &mut memos[k]);
                bp.piece_move = self.active_piece_move.take().flatten();
                if bp.piece_move.is_some() {
                    built.has_piece_moves = true;
                }
                if pe.keep_tags {
                    bp.tags = merge_source_and_graph_tags(&self.source_tags_of(pe), &bp.tags);
                }
                if text_wired {
                    bp.has_explicit_text = true;
                    bp.text = self.text_in(node, "text", pe, &mut memos[k]);
                } else if drawing_wired {
                    bp.drawing = Some(self.drawing_in(node, "drawing", pe, &mut memos[k]));
                } else {
                    let u = self.unit_of(pe);
                    bp.unit_text = u.text.clone();
                    bp.unit_raw = u.raw.clone();
                }
                built.pieces.push(bp);
            }
            let built_idx = self.built.len();
            self.built.push(built);

            let mut elem = if per == "unit" {
                let first = &pieces[g.pieces[0]];
                let mut e = Element::new(first.kind, first.syl, first.ch, first.furi);
                e.index = first.index;
                e.count = first.count;
                e
            } else {
                Element::new(UnitKind::Line, 0, -1, -1)
            };
            elem.built = Some(built_idx);
            out.push(elem);
        }
        out
    }

    fn compute(&mut self, node: usize, port: usize, e: &Element, memo: &mut Memo) -> NodeValue {
        let kind = self.c.nodes[node].kind;
        match kind {
            Kind::ForEach => {
                NodeValue::Number(f64::from(if port == 1 { e.index } else { e.count }))
            }
            Kind::Repeat
            | Kind::Frames
            | Kind::ClipGradient
            | Kind::Array
            | Kind::Particles
            | Kind::TextureLevels
            | Kind::Highlights => {
                let Some(l) = e.loops.iter().find(|l| l.node == node).cloned() else {
                    let id = self.c.nodes[node].graph.id.clone();
                    let pt = self.c.nodes[node].ports.outputs[port].port_type;
                    self.problems
                        .add(id, "was read outside its units", ProblemSeverity::Error);
                    return constant_of(&Value::Null, pt);
                };
                let name = self.c.nodes[node].ports.outputs[port].name.clone();
                if kind == Kind::Repeat {
                    return NodeValue::Number(f64::from(if name == "j" {
                        l.index
                    } else {
                        l.count
                    }));
                }
                self.loop_output(node, &l, &name, e)
            }
            Kind::Info => {
                let name = self.c.nodes[node].ports.outputs[port].name.clone();
                self.info(&name, e)
            }
            Kind::SourceTags => {
                let name = self.c.nodes[node].ports.outputs[port].name.clone();
                self.source_tag(&name, e)
            }
            Kind::Number | Kind::Text | Kind::Colour => {
                let n = &self.c.nodes[node];
                constant_of(&node_field(&n.graph, "value"), n.ports.outputs[0].port_type)
            }
            Kind::TextureNoise
            | Kind::TexturePattern
            | Kind::TextureCells
            | Kind::TextureImage
            | Kind::TextureMix
            | Kind::TextureAdjust => NodeValue::Number(0.0),
            Kind::Trace => NodeValue::Drawing(self.trace(node, e, memo)),
            Kind::TextureSample => {
                let at = self.point_in(node, "point", e, memo);
                let Some(texture) = self.texture_in(node, e, memo) else {
                    let id = self.c.nodes[node].graph.id.clone();
                    self.problems
                        .add(id, "needs a texture wired in", ProblemSeverity::Error);
                    return NodeValue::Number(0.0);
                };
                NodeValue::Number(textures::Sampler::new(&texture).at(at.x, at.y))
            }
            Kind::Point => {
                let x = self.number(node, "x", e, memo);
                let y = self.number(node, "y", e, memo);
                NodeValue::Point(NodePoint { x, y })
            }
            Kind::Choose => {
                let index = self.number(node, "index", e, memo);
                let n = &self.c.nodes[node];
                if !index.is_finite() || n.list.is_empty() {
                    let id = n.graph.id.clone();
                    let fallback =
                        n.list.first().cloned().unwrap_or_else(|| {
                            constant_of(&Value::Null, n.ports.outputs[0].port_type)
                        });
                    self.problems
                        .add(id, "has no value at that place", ProblemSeverity::Error);
                    return fallback;
                }
                let count = n.list.len() as i64;
                let k = (index.floor() as i64) - 1;
                let idx = k.rem_euclid(count) as usize;
                n.list[idx].clone()
            }
            Kind::Calculate => {
                let mode = self.c.nodes[node].mode.clone();
                let ease = self.c.nodes[node].text.clone();
                let mut ops = Operands {
                    ease: &ease,
                    ..Operands::default()
                };
                if let Some(op) = math_ops::operation(&mode) {
                    for inp in op.inputs {
                        if math_ops::is_point_input(inp.port) {
                            let p = self.point_in(node, inp.port, e, memo);
                            let mp = MathPoint { x: p.x, y: p.y };
                            if inp.port == "p" {
                                ops.p = mp;
                            } else {
                                ops.q = mp;
                            }
                        } else {
                            let v = self.number(node, inp.port, e, memo);
                            match inp.port {
                                "a" => ops.a = v,
                                "b" => ops.b = v,
                                "c" => ops.c = v,
                                "d" => ops.d = v,
                                "e" => ops.e = v,
                                _ => {}
                            }
                        }
                    }
                }
                let r = math_ops::calculated(&mode, &ops);
                if let Some(problem) = r.problem {
                    let id = self.c.nodes[node].graph.id.clone();
                    self.problems.add(id, problem, ProblemSeverity::Error);
                }
                NodeValue::Number(r.value)
            }
            Kind::Compare => {
                let a = self.number(node, "a", e, memo);
                let b = self.number(node, "b", e, memo);
                let res = match self.c.nodes[node].mode.as_str() {
                    "less" => a < b,
                    "less_or_equal" => a <= b,
                    "equal" => a == b,
                    "not_equal" => a != b,
                    "greater_or_equal" => a >= b,
                    _ => a > b,
                };
                NodeValue::Bool(res)
            }
            Kind::Progress => {
                let index = self.number(node, "index", e, memo);
                let count = self.number(node, "count", e, memo);
                let raw = if count > 1.0 {
                    (index - 1.0) / (count - 1.0)
                } else {
                    0.0
                };
                NodeValue::Number(math_ops::eased(raw, &self.c.nodes[node].mode))
            }
            Kind::Random => {
                let lo = self.number(node, "min", e, memo);
                let hi = self.number(node, "max", e, memo);
                let step = self.number(node, "step", e, memo);
                let scope_name = self.c.nodes[node].mode.clone();
                let u = random::unit_draw(self.seeded(node, e, &scope_name));
                if step > 0.0 {
                    let steps = ((hi - lo) / step).floor();
                    NodeValue::Number(lo + (u * (steps + 1.0)).floor() * step)
                } else {
                    NodeValue::Number(lo + u * (hi - lo))
                }
            }
            Kind::Retime => {
                let ls = self.line.macro_line.start_ms as f64;
                let le = self.line.macro_line.end_ms as f64;
                let a = self.number(node, "start_offset", e, memo);
                let b = self.number(node, "end_offset", e, memo);
                let (ss, se) = {
                    let u = self.unit_of(e);
                    (u.rel_start, u.rel_end)
                };
                let dur = se - ss;
                let (s, t) = match self.c.nodes[node].mode.as_str() {
                    "syl" => (ls + ss + a, ls + se + b),
                    "presyl" => (ls + ss + a, ls + ss + b),
                    "postsyl" => (ls + se + a, ls + se + b),
                    "line" => (ls + a, le + b),
                    "preline" => (ls + a, ls + b),
                    "postline" => (le + a, le + b),
                    "start2syl" => (ls + a, ls + ss + b),
                    "syl2end" => (ls + se + a, le + b),
                    "set" => (a, b),
                    "sylpct" => (ls + ss + a * dur / 100.0, ls + ss + b * dur / 100.0),
                    _ => (ls, le),
                };
                NodeValue::Number(if port == 0 { s } else { t })
            }
            Kind::Stagger => {
                let index = self.number(node, "index", e, memo);
                let count = self.number(node, "count", e, memo);
                let step = self.number(node, "step", e, memo);
                let val = match self.c.nodes[node].mode.as_str() {
                    "end" => (count - index) * step,
                    "centre" => (index - (count + 1.0) / 2.0).abs() * step,
                    _ => (index - 1.0) * step,
                };
                NodeValue::Number(val)
            }
            Kind::Tag => {
                let tag = self.c.nodes[node].mode.clone();
                let precision = self.c.nodes[node].precision;
                let mut out = self.tags_in(node, "before", e, memo);
                if tag == "raw" {
                    out.push_str(&self.text_in(node, "text", e, memo));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "fn" || tag == "r" {
                    out.push('\\');
                    out.push_str(&tag);
                    out.push_str(&self.text_in(node, "text", e, memo));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "pos" || tag == "org" {
                    let p = self.point_in(node, "point", e, memo);
                    out.push_str(&format!(
                        "\\{tag}({},{})",
                        format_tag_value(&tag, p.x, precision),
                        format_tag_value(&tag, p.y, precision),
                    ));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "clip" || tag == "iclip" {
                    if self.wired(node, "drawing") || !self.c.nodes[node].text.is_empty() {
                        let d = self.drawing_in(node, "drawing", e, memo);
                        out.push_str(&clip_tag_of(&tag, &d));
                        return NodeValue::Tags(NodeTags { text: out });
                    }
                    let a = self.point_in(node, "point", e, memo);
                    let b = self.point_in(node, "point2", e, memo);
                    out.push_str(&format!(
                        "\\{tag}({},{},{},{})",
                        format_tag_value(&tag, a.x, precision),
                        format_tag_value(&tag, a.y, precision),
                        format_tag_value(&tag, b.x, precision),
                        format_tag_value(&tag, b.y, precision),
                    ));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "fade" {
                    let args: Vec<String> = self.c.nodes[node]
                        .list
                        .iter()
                        .map(|v| match *v {
                            NodeValue::Number(d) => format_tag_int(d),
                            _ => "0".to_owned(),
                        })
                        .collect();
                    out.push_str(&format!("\\fade({})", args.join(",")));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "c" || (tag.len() == 2 && tag.ends_with('c')) {
                    let c = self.colour_in(node, "colour", e, memo);
                    out.push_str(&format!("\\{tag}{}", format_tag_colour(c)));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                if tag == "alpha" || (tag.len() == 2 && tag.ends_with('a')) {
                    let a = self.number(node, "alpha", e, memo);
                    out.push_str(&format!("\\{tag}{}", format_tag_alpha(a)));
                    return NodeValue::Tags(NodeTags { text: out });
                }
                let val = self.number(node, "value", e, memo);
                out.push_str(&format!(
                    "\\{tag}{}",
                    format_tag_value(&tag, val, precision)
                ));
                NodeValue::Tags(NodeTags { text: out })
            }
            Kind::Tags => {
                let mut out = self.tags_in(node, "before", e, memo);
                let rows = self.c.nodes[node].tag_rows.clone();
                let precision = self.c.nodes[node].precision;
                for row in rows {
                    let Some(spec) = node_tag_spec(&row.tag) else {
                        continue;
                    };
                    let from_port = row.input && self.wired(node, &row.tag);
                    match spec.kind {
                        TagValueKind::Raw => {
                            if from_port {
                                out.push_str(&self.text_in(node, &row.tag, e, memo));
                            } else if let Some(s) = row.value.as_str() {
                                out.push_str(s);
                            }
                        }
                        TagValueKind::Font | TagValueKind::Style => {
                            out.push('\\');
                            out.push_str(&row.tag);
                            if from_port {
                                out.push_str(&self.text_in(node, &row.tag, e, memo));
                            } else if let Some(s) = row.value.as_str() {
                                out.push_str(s);
                            }
                        }
                        TagValueKind::Point => {
                            let p = if from_port {
                                self.point_in(node, &row.tag, e, memo)
                            } else if let Some(arr) = row.value.as_array() {
                                NodePoint {
                                    x: arr.first().and_then(Value::as_f64).unwrap_or(0.0),
                                    y: arr.get(1).and_then(Value::as_f64).unwrap_or(0.0),
                                }
                            } else {
                                NodePoint::default()
                            };
                            out.push_str(&format!(
                                "\\{}({},{})",
                                row.tag,
                                format_tag_value(&row.tag, p.x, precision),
                                format_tag_value(&row.tag, p.y, precision),
                            ));
                        }
                        TagValueKind::Clip => {
                            if from_port {
                                let d = self.drawing_in(node, &row.tag, e, memo);
                                out.push_str(&clip_tag_of(&row.tag, &d));
                            } else if let Some(s) = row.value.as_str() {
                                out.push_str(&clip_tag_of(
                                    &row.tag,
                                    &NodeDrawing {
                                        commands: s.to_owned(),
                                        scale: 1,
                                    },
                                ));
                            } else if let Some(a) = row.value.as_array()
                                && a.len() >= 4
                            {
                                out.push_str(&format!(
                                    "\\{}({},{},{},{})",
                                    row.tag,
                                    format_tag_value(
                                        &row.tag,
                                        a[0].as_f64().unwrap_or(0.0),
                                        precision
                                    ),
                                    format_tag_value(
                                        &row.tag,
                                        a[1].as_f64().unwrap_or(0.0),
                                        precision
                                    ),
                                    format_tag_value(
                                        &row.tag,
                                        a[2].as_f64().unwrap_or(0.0),
                                        precision
                                    ),
                                    format_tag_value(
                                        &row.tag,
                                        a[3].as_f64().unwrap_or(0.0),
                                        precision
                                    ),
                                ));
                            }
                        }
                        TagValueKind::Fade7 => {
                            if from_port {
                                out.push_str(&format!(
                                    "\\fade({})",
                                    self.text_in(node, &row.tag, e, memo)
                                ));
                            } else if let Some(arr) = row.value.as_array() {
                                let args: Vec<String> = arr
                                    .iter()
                                    .map(|v| format_tag_int(v.as_f64().unwrap_or(0.0)))
                                    .collect();
                                out.push_str(&format!("\\fade({})", args.join(",")));
                            }
                        }
                        TagValueKind::Colour => {
                            let c = if from_port {
                                self.colour_in(node, &row.tag, e, memo)
                            } else {
                                colour_of(&row.value)
                            };
                            out.push_str(&format!("\\{}{}", row.tag, format_tag_colour(c)));
                        }
                        TagValueKind::Alpha => {
                            let a = if from_port {
                                self.number(node, &row.tag, e, memo)
                            } else {
                                row.value.as_f64().unwrap_or(0.0)
                            };
                            out.push_str(&format!("\\{}{}", row.tag, format_tag_alpha(a)));
                        }
                        TagValueKind::Number | TagValueKind::Integer => {
                            let v = if from_port {
                                self.number(node, &row.tag, e, memo)
                            } else {
                                row.value.as_f64().unwrap_or(0.0)
                            };
                            out.push_str(&format!(
                                "\\{}{}",
                                row.tag,
                                format_tag_value(&row.tag, v, precision)
                            ));
                        }
                    }
                }
                NodeValue::Tags(NodeTags { text: out })
            }
            Kind::Move => {
                let mode = self.c.nodes[node].mode.clone();
                let timed = self.c.nodes[node].flag;
                let relative = self.c.nodes[node].relative;
                let precision = self.c.nodes[node].precision;
                let before = self.tags_in(node, "before", e, memo);

                let compute_rel = |this: &mut Self, memo: &mut Memo| {
                    let (ux, uy) = {
                        let u = this.unit_of(e);
                        (u.x, u.y)
                    };
                    let rot = this.number(node, "rotation", e, memo);
                    let sc = this.number(node, "scale", e, memo);
                    let rad = rot * PI / 180.0;
                    let (c, s, k) = (rad.exact_cos(), rad.exact_sin(), sc / 100.0);
                    move |o: NodePoint| NodePoint {
                        x: ux + to_thousandths((o.x * c + o.y * s) * k),
                        y: uy + to_thousandths((-o.x * s + o.y * c) * k),
                    }
                };

                if mode == "pieces" {
                    if self.active_piece_move.is_none() {
                        let id = self.c.nodes[node].graph.id.clone();
                        self.problems.add(
                            id,
                            "moves pieces only inside a Build",
                            ProblemSeverity::Error,
                        );
                        return NodeValue::Tags(NodeTags { text: before });
                    }
                    let t_start = if timed {
                        self.number(node, "t1", e, memo)
                    } else {
                        e.piece_span.map_or(0.0, |s| s.0)
                    };
                    let t_end = if timed {
                        self.number(node, "t2", e, memo)
                    } else {
                        e.piece_span.map_or(0.0, |s| s.1)
                    };
                    if !t_start.is_finite() || !t_end.is_finite() {
                        let id = self.c.nodes[node].graph.id.clone();
                        self.problems.add(
                            id,
                            "got a time that is not a number",
                            ProblemSeverity::Error,
                        );
                        return NodeValue::Tags(NodeTags { text: before });
                    }
                    let points = if is_lua_node(&self.c.nodes[node].graph) {
                        match self
                            .move_lua_paths
                            .get(&node)
                            .and_then(|v| v.get(self.piece_index))
                        {
                            Some(pts) => pts.clone(),
                            None => return NodeValue::Tags(NodeTags { text: before }),
                        }
                    } else {
                        let path_str = self.c.nodes[node].move_path.clone();
                        let parsed = match parse_move_path(&path_str) {
                            Ok(pts) => pts,
                            Err(err) => {
                                let id = self.c.nodes[node].graph.id.clone();
                                self.problems.add(id, err, ProblemSeverity::Error);
                                return NodeValue::Tags(NodeTags { text: before });
                            }
                        };
                        if relative {
                            let place = compute_rel(self, memo);
                            parsed
                                .into_iter()
                                .map(|(x, y)| place(NodePoint { x, y }))
                                .collect()
                        } else {
                            parsed
                                .into_iter()
                                .map(|(x, y)| NodePoint { x, y })
                                .collect()
                        }
                    };
                    let id = self.c.nodes[node].graph.id.clone();
                    let timing = self.c.nodes[node].move_timing.clone();
                    self.active_piece_move = Some(Some(PieceMove {
                        node_id: id,
                        points,
                        timing,
                        t_start,
                        t_end,
                        precision,
                    }));
                    let mut out = before;
                    out.push(MOVE_SENTINEL);
                    return NodeValue::Tags(NodeTags { text: out });
                }

                let mut a = self.point_in(node, "from", e, memo);
                let mut b = self.point_in(node, "to", e, memo);
                if relative {
                    let place = compute_rel(self, memo);
                    a = place(a);
                    b = place(b);
                }
                let mut out = format!(
                    "{before}\\move({},{},{},{}",
                    format_tag_value("move", a.x, precision),
                    format_tag_value("move", a.y, precision),
                    format_tag_value("move", b.x, precision),
                    format_tag_value("move", b.y, precision),
                );
                if timed {
                    let t1 = self.number(node, "t1", e, memo);
                    let t2 = self.number(node, "t2", e, memo);
                    out.push_str(&format!(",{},{}", format_tag_int(t1), format_tag_int(t2)));
                }
                out.push(')');
                NodeValue::Tags(NodeTags { text: out })
            }
            Kind::Fade => {
                let before = self.tags_in(node, "before", e, memo);
                let fi = self.number(node, "fade_in", e, memo);
                let fo = self.number(node, "fade_out", e, memo);
                NodeValue::Tags(NodeTags {
                    text: format!(
                        "{before}\\fad({},{})",
                        format_tag_int(fi),
                        format_tag_int(fo)
                    ),
                })
            }
            Kind::Transform => {
                let before = self.tags_in(node, "before", e, memo);
                let timed = self.c.nodes[node].flag;
                let precision = self.c.nodes[node].precision;
                let mut out = format!("{before}\\t(");
                if timed {
                    let t1 = self.number(node, "t1", e, memo);
                    let t2 = self.number(node, "t2", e, memo);
                    out.push_str(&format!("{},{},", format_tag_int(t1), format_tag_int(t2)));
                }
                let accel = self.number(node, "accel", e, memo);
                if accel != 1.0 {
                    out.push_str(&format!("{},", format_tag_value("t", accel, precision)));
                }
                let inner = self.tags_in(node, "tags", e, memo);
                out.push_str(&inner);
                out.push(')');
                NodeValue::Tags(NodeTags { text: out })
            }
            Kind::Gradient => {
                let p = self.number(node, "progress", e, memo);
                NodeValue::Colour(gradient_at(&self.c.nodes[node].list, p))
            }
            Kind::Shape => {
                let n = &self.c.nodes[node];
                NodeValue::Drawing(NodeDrawing {
                    commands: n.text.clone(),
                    scale: n.number as i32,
                })
            }
            Kind::TextShape => self.text_shape(node, port, e, memo),
            Kind::CombineShapes => {
                let op = self.c.nodes[node].mode.clone();
                let a = self.drawing_in(node, "a", e, memo);
                let b = self.drawing_in(node, "b", e, memo);
                NodeValue::Drawing(combined_shape(&op, &a, &b))
            }
            Kind::AudioPeaks => self.audio_peak(node, port, e, memo),
            Kind::Join => self.join(node),
            Kind::Build => {
                if e.piece_owner != node || e.piece_span.is_none() {
                    let id = self.c.nodes[node].graph.id.clone();
                    self.problems
                        .add(id, "was read outside its units", ProblemSeverity::Error);
                    return NodeValue::Number(0.0);
                }
                let span = e.piece_span.unwrap();
                let name = &self.c.nodes[node].ports.outputs[port].name;
                NodeValue::Number(if name == "piece_start" {
                    span.0
                } else {
                    span.1
                })
            }
            Kind::Lua => self.lua_single(node, port, e, memo),
            Kind::Emit | Kind::InlineFx => NodeValue::Number(0.0),
        }
    }

    fn audio_peak(&mut self, node: usize, port: usize, e: &Element, memo: &mut Memo) -> NodeValue {
        let id = self.c.nodes[node].graph.id.clone();
        let Some(audio) = self.audio else {
            self.problems.add(
                id,
                "No audio to read, so the levels are 0.",
                ProblemSeverity::Warning,
            );
            return NodeValue::Number(0.0);
        };
        if audio.is_noop() {
            self.problems.add(
                id,
                "No audio to read, so the levels are 0.",
                ProblemSeverity::Warning,
            );
            return NodeValue::Number(0.0);
        }
        if audio.sample_rate().unwrap_or(0) == 0 {
            self.problems.add(
                id,
                "waits for the audio to open, so it gives 0",
                ProblemSeverity::Warning,
            );
            return NodeValue::Number(0.0);
        }
        let line_start = self.line.macro_line.start_ms as f64;
        let (rel_start, rel_end) = {
            let u = self.unit_of(e);
            (u.rel_start, u.rel_end)
        };
        let start = if self.wired(node, "start") || self.c.nodes[node].start.is_some() {
            self.number(node, "start", e, memo)
        } else {
            line_start + rel_start
        };
        let end = if self.wired(node, "end") || self.c.nodes[node].end.is_some() {
            self.number(node, "end", e, memo)
        } else {
            line_start + rel_end
        };
        let mode = self.c.nodes[node].mode.clone();
        if !start.is_finite() || !end.is_finite() || end < start || (mode == "span" && end <= start)
        {
            return NodeValue::Number(0.0);
        }
        let smooth = self.c.nodes[node].number.max(0.0);
        let average_buckets = |b: &AudioPeakBuckets| -> f64 {
            if b.min.is_empty() {
                return 0.0;
            }
            let (mut sum_level, mut sum_low, mut sum_high) = (0.0, 0.0, 0.0);
            for (&mn, &mx) in b.min.iter().zip(b.max.iter()) {
                let lo = f64::from(mn) / 32768.0;
                let hi = f64::from(mx) / 32768.0;
                sum_low += lo;
                sum_high += hi;
                sum_level += lo.abs().max(hi.abs());
            }
            let count = b.min.len() as f64;
            match port {
                0 => sum_level / count,
                1 => sum_low / count,
                _ => sum_high / count,
            }
        };
        let report_err = |problems: &mut RunProblems, err: AudioPeaksError| {
            let msg = match err {
                AudioPeaksError::NoAudio => "No audio to read, so the levels are 0.",
                AudioPeaksError::Loading => "waits for the audio to open, so it gives 0",
                AudioPeaksError::TooLongWhileLoading => {
                    "reads a span too long while the audio is still loading, so it gives 0"
                }
            };
            problems.add(id.clone(), msg, ProblemSeverity::Warning);
        };

        if mode == "span" {
            if smooth <= 0.0 {
                let lo_ms = start.max(0.0) as i64;
                let hi_ms = end.max(1.0) as i64;
                match audio.peaks(lo_ms, hi_ms, 1) {
                    Ok(peaks) => return NodeValue::Number(average_buckets(&peaks)),
                    Err(err) => {
                        report_err(&mut self.problems, err);
                        return NodeValue::Number(0.0);
                    }
                }
            }
            let samples = ((smooth / 10.0).round() as i32 + 1).clamp(3, 65);
            let (mut sum_level, mut sum_low, mut sum_high) = (0.0, 0.0, 0.0);
            for k in 0..samples {
                let dt = -smooth / 2.0 + smooth * f64::from(k) / f64::from(samples - 1);
                let s0 = start + dt;
                let e0 = end + dt;
                if e0 <= 0.0 {
                    continue;
                }
                let lo_ms = s0.max(0.0) as i64;
                let hi_ms = e0.max((lo_ms + 1) as f64) as i64;
                match audio.peaks(lo_ms, hi_ms, 1) {
                    Ok(peaks) => {
                        if let (Some(&mn), Some(&mx)) = (peaks.min.first(), peaks.max.first()) {
                            let lo = f64::from(mn) / 32768.0;
                            let hi = f64::from(mx) / 32768.0;
                            sum_low += lo;
                            sum_high += hi;
                            sum_level += lo.abs().max(hi.abs());
                        }
                    }
                    Err(err) => {
                        report_err(&mut self.problems, err);
                        return NodeValue::Number(0.0);
                    }
                }
            }
            let sum = match port {
                0 => sum_level,
                1 => sum_low,
                _ => sum_high,
            };
            return NodeValue::Number(sum / f64::from(samples));
        }

        let moment = match mode.as_str() {
            "start" => start,
            "end" => end,
            _ => (start + end) / 2.0,
        };
        let window = smooth.max(10.0);
        let win_start = moment - window / 2.0;
        let win_end = moment + window / 2.0;
        if win_end <= 0.0 {
            return NodeValue::Number(0.0);
        }
        let buckets = if smooth <= 10.0 {
            1
        } else {
            ((window / 10.0).round() as usize).clamp(1, 256)
        };
        let lo_ms = win_start.max(0.0) as i64;
        let hi_ms = win_end.max((lo_ms + 1) as f64) as i64;
        match audio.peaks(lo_ms, hi_ms, buckets) {
            Ok(peaks) => NodeValue::Number(average_buckets(&peaks)),
            Err(err) => {
                report_err(&mut self.problems, err);
                NodeValue::Number(0.0)
            }
        }
    }

    fn text_shape(&mut self, node: usize, port: usize, e: &Element, memo: &mut Memo) -> NodeValue {
        let text = if self.wired(node, "text") {
            self.text_in(node, "text", e, memo)
        } else {
            self.unit_of(e).text.clone()
        };
        if !self.outlines.contains_key(&text) {
            let id = self.c.nodes[node].graph.id.clone();
            let outline = match self.glyphs {
                None => {
                    self.problems.add(
                        id,
                        "has no fonts to draw with, so it gives an empty drawing",
                        ProblemSeverity::Error,
                    );
                    TextOutline::default()
                }
                Some(port) if port.is_noop() => {
                    self.problems.add(
                        id,
                        "has no fonts to draw with, so it gives an empty drawing",
                        ProblemSeverity::Error,
                    );
                    TextOutline::default()
                }
                Some(port) => {
                    let style = glyph_style_of(&self.line.style);
                    match port.outline(&style, &text) {
                        Some(o) => o,
                        None => {
                            self.problems.add(
                                id,
                                format!(
                                    "can't read the Style's font \"{}\", so it gives an empty drawing",
                                    style.family
                                ),
                                ProblemSeverity::Error,
                            );
                            TextOutline::default()
                        }
                    }
                }
            };
            self.outlines.insert(text.clone(), outline);
        }
        let o = &self.outlines[&text];
        match port {
            1 => NodeValue::Number(o.width),
            2 => NodeValue::Number(o.height),
            _ => NodeValue::Drawing(NodeDrawing {
                commands: o.drawing.clone(),
                scale: 1,
            }),
        }
    }

    fn lua_single(&mut self, node: usize, port: usize, e: &Element, memo: &mut Memo) -> NodeValue {
        let one = vec![e.clone()];
        let mut memos = vec![memo.clone()];
        if !self.lua_batch(node, &one, &mut memos) {
            let pt = self.c.nodes[node].ports.outputs[port].port_type;
            return constant_of(&Value::Null, pt);
        }
        *memo = memos.into_iter().next().unwrap();
        let slot = self.c.nodes[node].first_slot + port;
        memo[slot].clone().unwrap_or_default()
    }

    fn lua_batch(&mut self, node: usize, elements: &[Element], memos: &mut [Memo]) -> bool {
        let id = self.c.nodes[node].graph.id.clone();
        let Some(lua) = self.lua else {
            self.problems
                .add(id, "has no Lua helper to run it", ProblemSeverity::Error);
            return false;
        };
        let input_specs: Vec<NodePortSpec> = self.c.nodes[node]
            .ports
            .inputs
            .iter()
            .map(|p| NodePortSpec {
                name: p.name.clone(),
                port_type: port_type_to_protocol(p.port_type),
            })
            .collect();
        let output_specs: Vec<NodePortSpec> = self.c.nodes[node]
            .ports
            .outputs
            .iter()
            .map(|p| NodePortSpec {
                name: p.name.clone(),
                port_type: port_type_to_protocol(p.port_type),
            })
            .collect();
        let input_names: Vec<String> = input_specs.iter().map(|p| p.name.clone()).collect();
        let mut rows = Vec::with_capacity(elements.len());
        for (i, elem) in elements.iter().enumerate() {
            let mut row = Vec::with_capacity(input_names.len());
            for name in &input_names {
                row.push(self.input(node, name, elem, &mut memos[i]));
            }
            rows.push(row);
        }
        let call = NodeCall {
            node: id.clone(),
            code: self.c.nodes[node].text.clone(),
            inputs: input_specs,
            outputs: output_specs,
            rows,
        };
        let res = lua.run(&call);
        let result = match res {
            Ok(r) => r,
            Err(err) => {
                if err.stops_run {
                    self.lua_stopped.store(true, Ordering::SeqCst);
                }
                self.problems.add(id, err.message, ProblemSeverity::Error);
                return false;
            }
        };
        if result.len() != elements.len() {
            self.problems
                .add(id, "gave a wrong number of rows", ProblemSeverity::Error);
            return false;
        }
        let out_count = self.c.nodes[node].ports.outputs.len();
        let first_slot = self.c.nodes[node].first_slot;
        for (i, row) in result.into_iter().enumerate() {
            if row.len() != out_count {
                self.problems
                    .add(id, "gave a wrong number of outputs", ProblemSeverity::Error);
                return false;
            }
            for (k, val) in row.into_iter().enumerate() {
                self.trace_value(node, k, &val);
                memos[i][first_slot + k] = Some(val);
            }
        }
        true
    }

    fn emit(&mut self, emit_rank: usize, out: &mut Vec<Generated>) -> bool {
        let node = self.c.emits[emit_rank];
        let units_idx = self.c.nodes[node].in_idx("units");
        let parent = self.c.nodes[node].inputs[units_idx].node;
        let elements = self.expand(parent);
        let mut memos = vec![vec![None; self.c.slots]; elements.len()];
        if !elements.is_empty() {
            let lua_nodes = self.c.emit_lua[emit_rank].clone();
            for lua_node in lua_nodes {
                if !self.lua_batch(lua_node, &elements, &mut memos) {
                    return false;
                }
            }
        }
        let effect = generated_effect(self.name);
        let start_wired = self.wired(node, "start");
        let end_wired = self.wired(node, "end");
        let text_wired = self.wired(node, "text");
        let drawing_wired = self.wired(node, "drawing");
        let mode = self.c.nodes[node].mode.clone();

        for (i, e) in elements.iter().enumerate() {
            if self.stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                return false;
            }
            let memo = &mut memos[i];
            if !matches!(self.input(node, "when", e, memo), NodeValue::Bool(true)) {
                continue;
            }
            let start = if start_wired {
                self.number(node, "start", e, memo)
            } else if let Some(bi) = e.built {
                self.built[bi].start_ms as f64
            } else {
                self.line.macro_line.start_ms as f64
            };
            let end = if end_wired {
                self.number(node, "end", e, memo)
            } else if let Some(bi) = e.built {
                self.built[bi].end_ms as f64
            } else {
                self.line.macro_line.end_ms as f64
            };
            let layer = self.number(node, "layer", e, memo);
            if !start.is_finite() || !end.is_finite() || !layer.is_finite() {
                let id = self.c.nodes[node].graph.id.clone();
                self.problems.add(
                    id,
                    "got a time or Layer that is not a number",
                    ProblemSeverity::Error,
                );
                continue;
            }
            let mut tags = self.tags_in(node, "tags", e, memo);
            let mut text = String::new();
            let mut formatted_built = false;
            if text_wired {
                text = self.text_in(node, "text", e, memo);
            } else if drawing_wired {
                let d = self.drawing_in(node, "drawing", e, memo);
                tags.push_str(&format!("\\p{}", d.scale));
                text = d.commands;
            } else if let Some(bi) = e.built {
                let built_clone = self.built[bi].clone();
                let mut move_problems: Vec<(String, String)> = Vec::new();
                let mut move_traces: Vec<(String, String)> = Vec::new();
                let mut on_problem = |id: &str, msg: String| {
                    move_problems.push((id.to_owned(), msg));
                };
                let mut on_trace = |id: &str, resolved: &str| {
                    move_traces.push((id.to_owned(), resolved.to_owned()));
                };
                text = format_built_line_with_moves(
                    &built_clone,
                    &tags,
                    &mode,
                    self.line,
                    None,
                    Some(self.extents_mutex),
                    self.play_res_x,
                    self.play_res_y,
                    self.x_factor,
                    &mut on_problem,
                    self.trace
                        .as_ref()
                        .map(|_| &mut on_trace as &mut dyn FnMut(&str, &str)),
                );
                for (id, msg) in move_problems {
                    self.problems.add(id, msg, ProblemSeverity::Error);
                }
                if let Some(trace) = self.trace.as_deref_mut() {
                    for (id, resolved) in move_traces {
                        trace
                            .values
                            .entry(id)
                            .or_default()
                            .entry("tags".to_owned())
                            .or_insert(NodeValue::Tags(NodeTags { text: resolved }));
                    }
                }
                formatted_built = true;
            } else if mode != "none" {
                let u = self.unit_of(e);
                text = if mode == "raw" {
                    u.raw.clone()
                } else {
                    u.text.clone()
                };
            }
            if e.keep_tags && !formatted_built {
                tags = merge_source_and_graph_tags(&self.source_tags_of(e), &tags);
            }
            let mut d = self.line.macro_line.clone();
            d.comment = false;
            d.layer = layer as i32;
            d.start_ms = to_centiseconds_ms(start);
            d.end_ms = to_centiseconds_ms(end);
            d.style = self.unit_of(e).style.clone();
            d.effect = effect.clone();
            d.text = if formatted_built || tags.is_empty() {
                text
            } else {
                format!("{{{tags}}}{text}")
            };
            if d.text.len() > MAX_GENERATED_LINE_BYTES {
                let maker = self.drawing_maker(e, memo, d.text.len()).unwrap_or(node);
                let id = self.c.nodes[maker].graph.id.clone();
                self.problems.add(
                    id,
                    "makes a Line larger than 256 KB: use fewer levels, a larger cell or tolerance, blocky mode or a smaller region",
                    ProblemSeverity::Error,
                );
                continue;
            }

            let mut key = Vec::with_capacity(4 + e.loops.len());
            key.push(match e.kind {
                UnitKind::Line => 0,
                UnitKind::Furi => 2,
                UnitKind::Syl | UnitKind::Char => 1,
            });
            key.push(if e.kind == UnitKind::Furi {
                e.furi
            } else {
                e.syl
            });
            key.push(emit_rank as i32);
            key.push(e.ch);
            for l in &e.loops {
                key.push(l.index);
            }
            out.push(Generated {
                key,
                line: line_from_macro(&d),
            });
        }
        true
    }
}

fn is_template_comment(line: &Line) -> bool {
    if !line.comment {
        return false;
    }
    let effect = String::from_utf8_lossy(&line.effect);
    let first = effect.split_whitespace().next().unwrap_or("");
    first == "template" || first == "code"
}

fn is_karaoke_line(line: &Line) -> bool {
    let effect = String::from_utf8_lossy(&line.effect);
    (effect.is_empty() && !line.comment) || effect.contains("karaoke") || effect.contains("Karaoke")
}

fn is_legacy_generated_line(line: &Line) -> bool {
    !line.comment && line.effect == b"fx"
}

/// Returns whether `line` is eligible as a typesetting source line (`target: lines`).
pub fn is_typesetting_source(line: &Line) -> bool {
    graph_name_of(line).is_none()
        && !is_template_comment(line)
        && !is_legacy_generated_line(line)
        && !line.effect.starts_with(b"fx ")
}

/// Returns every candidate source line in `document` for `graph`.
pub fn graph_candidates<'a>(
    document: &'a SubtitleDocument,
    style: &str,
    graph: &NodeGraph,
) -> Vec<&'a Line> {
    let mut candidates = every_candidate(document, style, graph);
    if graph.target == GraphTarget::Lines {
        let taken = lines_with_a_maker(document);
        candidates.retain(|line| !taken.contains(&line.id));
    }
    candidates
}

fn every_candidate<'a>(
    document: &'a SubtitleDocument,
    style: &str,
    graph: &NodeGraph,
) -> Vec<&'a Line> {
    let comments_make_nothing = runs_its_own_graphs(document);
    document
        .lines()
        .filter(|l| {
            if comments_make_nothing && l.comment {
                return false;
            }
            if graph.target == GraphTarget::Lines {
                is_typesetting_source(l)
            } else {
                is_karaoke_line(l) && (graph.all_styles || l.style == style.as_bytes())
            }
        })
        .map(|l| &**l)
        .collect()
}

/// Resolves stored `sources` (for `Lines`) or `skip` (for `Karaoke`) refs on `graph`.
pub fn stored_choice(
    document: &SubtitleDocument,
    name: &str,
    style: &str,
    graph: &NodeGraph,
) -> GraphChoice {
    let id_of = |line| block_id(document, line);
    stored_choice_with(document, name, style, graph, &id_of)
}

fn stored_choice_with(
    document: &SubtitleDocument,
    name: &str,
    style: &str,
    graph: &NodeGraph,
    id_of: &dyn Fn(LineId) -> Option<String>,
) -> GraphChoice {
    let typesetting = graph.target == GraphTarget::Lines;
    let refs = if typesetting {
        &graph.sources
    } else {
        &graph.skip
    };
    let cands = every_candidate(document, style, graph);
    let found = resolve_line_refs_with(&cands, refs, id_of);
    let with_a_maker = if typesetting && !refs.is_empty() {
        lines_with_a_maker(document)
    } else {
        BTreeSet::new()
    };
    let is_taken = |line: &LineId| with_a_maker.contains(line);
    let (taken, lines) = found.lines.into_iter().partition(is_taken);
    let mut choice = GraphChoice {
        lines,
        taken,
        missing: found.missing,
    };
    if !typesetting || !refs.is_empty() {
        return choice;
    }
    let mut last: Option<LineId> = None;
    for l in document.lines() {
        if is_generated_by(l, name) {
            if let Some(owner) = (l.generated_from.0 != 0)
                .then_some(l.generated_from)
                .or(last)
            {
                choice.lines.insert(owner);
            }
            continue;
        }
        last = is_typesetting_source(l).then_some(l.id);
    }
    choice
}

/// Computes the active source-line filter for `graph` (`None` means all karaoke candidates).
pub fn chosen_sources(
    document: &SubtitleDocument,
    name: &str,
    style: &str,
    graph: &NodeGraph,
) -> Option<BTreeSet<LineId>> {
    let id_of = |line| block_id(document, line);
    chosen_sources_with(document, name, style, graph, &id_of)
}

/// [`chosen_sources`], for a Document whose Lines have the `.hss` ids that `id_of` gives.
pub fn chosen_sources_with(
    document: &SubtitleDocument,
    name: &str,
    style: &str,
    graph: &NodeGraph,
    id_of: &dyn Fn(LineId) -> Option<String>,
) -> Option<BTreeSet<LineId>> {
    let choice = stored_choice_with(document, name, style, graph, id_of);
    if graph.target == GraphTarget::Lines {
        return Some(choice.lines);
    }
    if choice.lines.is_empty() {
        return None;
    }
    let kept = graph_candidates(document, style, graph)
        .into_iter()
        .filter(|l| !choice.lines.contains(&l.id))
        .map(|l| l.id)
        .collect();
    Some(kept)
}

fn is_kara_ok_document(document: &SubtitleDocument, new_document: bool) -> bool {
    if let Some(val) = document.script_info(b"Karaoke Templater") {
        let s = String::from_utf8_lossy(val).trim().to_ascii_lowercase();
        if s == "karaok" {
            return true;
        }
        if s == "aegisub 3.2.2" {
            return false;
        }
    }
    let mut has_template = false;
    for l in document.lines() {
        if !l.comment {
            continue;
        }
        if is_template_comment(l) {
            has_template = true;
            let eff = String::from_utf8_lossy(&l.effect);
            if eff
                .split_whitespace()
                .any(|w| matches!(w, "lsyl" | "lword" | "lchar" | "word" | "fchar" | "all"))
            {
                return true;
            }
        }
    }
    if has_template { false } else { new_document }
}

fn cache_key(
    c: &Compiled,
    emit_rank: usize,
    line: &LaidLine,
    name: &str,
    audio: &str,
    typesetting: bool,
    line_seed: Option<u64>,
) -> String {
    let suffix = if typesetting { "\x1eL" } else { "" };
    let line_seed = line_seed.map_or_else(String::new, |seed| format!("\x1eS{seed}"));
    format!(
        "{name}\x1e{}\x1e{}\x1e{}\x1e{audio}{suffix}{line_seed}",
        c.flat.seed, c.emit_signature[emit_rank], line.signature
    )
}

/// Evaluates `graph` deterministically over `document` and returns the generated lines and diagnostics.
pub fn run_node_effect(
    document: &SubtitleDocument,
    name: &str,
    style: &str,
    graph: &NodeGraph,
    mut options: NodeEffectOptions<'_>,
) -> NodeEffectRun {
    let began = Instant::now();
    let _plugins_held = PluginNodesHeld::new();
    let mut run = NodeEffectRun {
        name: name.to_owned(),
        ran: false,
        complete: options.sources.is_none(),
        typesetting: graph.target == GraphTarget::Lines,
        ..NodeEffectRun::default()
    };

    if !is_graph_name(name) {
        run.problems.push(NodeEffectProblem {
            node: String::new(),
            line: None,
            message: format!("\"{name}\" cannot name a graph"),
            severity: ProblemSeverity::Error,
        });
        run.seconds = began.elapsed().as_secs_f64();
        return run;
    }
    for p in validate_graph(graph) {
        run.problems.push(NodeEffectProblem {
            node: p.node,
            line: None,
            message: if p.port.is_empty() {
                p.message
            } else {
                format!("{} {}", p.port, p.message)
            },
            severity: ProblemSeverity::Error,
        });
    }
    if options.measure.is_none() {
        run.problems.push(NodeEffectProblem {
            node: String::new(),
            line: None,
            message: "no text measurement is available".to_owned(),
            severity: ProblemSeverity::Error,
        });
    }
    let typesetting = graph.target == GraphTarget::Lines;
    if typesetting && options.sources.is_none() {
        run.problems.push(NodeEffectProblem {
            node: String::new(),
            line: None,
            message: "targets the Lines you choose, and none were chosen".to_owned(),
            severity: ProblemSeverity::Error,
        });
    }
    if !run.problems.is_empty() {
        run.seconds = began.elapsed().as_secs_f64();
        return run;
    }

    let flat = match flatten_graph(graph) {
        Ok(f) => f,
        Err(err) => {
            run.problems.push(NodeEffectProblem {
                node: err.node,
                line: None,
                message: err.message,
                severity: ProblemSeverity::Error,
            });
            run.seconds = began.elapsed().as_secs_f64();
            return run;
        }
    };
    let compiled = compile(flat, ImageLoading::Load(options.images));
    if compiled
        .problems
        .iter()
        .any(|p| p.severity == ProblemSeverity::Error)
    {
        run.problems = compiled.problems;
        run.seconds = began.elapsed().as_secs_f64();
        return run;
    }
    run.problems.extend(compiled.problems.iter().cloned());
    if !options.trust_lua {
        for &lua_idx in &compiled.lua {
            if plugin_of_node_type(&compiled.nodes[lua_idx].graph.node_type).is_none() {
                run.problems.push(NodeEffectProblem {
                    node: compiled.nodes[lua_idx].graph.id.clone(),
                    line: None,
                    message: "runs only once you trust this Document's Lua".to_owned(),
                    severity: ProblemSeverity::Error,
                });
            }
        }
        if run
            .problems
            .iter()
            .any(|p| p.severity == ProblemSeverity::Error)
        {
            run.seconds = began.elapsed().as_secs_f64();
            return run;
        }
    }
    run.ran = true;

    let measure_port = options.measure.unwrap();
    let mut extents = ExtentsCache::new(measure_port);
    let mut layout = Layout::from_document(document, &mut extents, options.video);
    if lacks_script_resolution(written_script_resolution_doc(document)) {
        run.resolution = Some(layout_resolution_doc(document, options.video));
    }
    let mut info_count = 0usize;
    let mut style_count = 0usize;
    let head = options.before_lines.unwrap_or(document);
    for section in &head.parts().sections {
        for rec in section.records.iter() {
            if section.kind == SectionKind::ScriptInfo && matches!(rec, Record::Property(_)) {
                info_count += 1;
            }
            if section.kind == SectionKind::Styles && matches!(rec, Record::Style(_)) {
                style_count += 1;
            }
        }
    }
    let mut li = (info_count + style_count + layout.furigana_styles_added()) as f64;
    li += options
        .before_lines
        .map_or(0, |before| before.lines().count()) as f64;
    let kara_ok = is_kara_ok_document(head, options.new_document);

    let mut lines: Vec<LaidLine> = Vec::new();
    let mut layout_problems: Vec<Vec<String>> = Vec::new();
    for l in document.lines() {
        if is_generated_by(l, name) {
            continue;
        }
        li += 1.0;
        let eligible = if typesetting {
            is_typesetting_source(l)
        } else {
            is_karaoke_line(l) && (graph.all_styles || l.style == style.as_bytes())
        };
        if !eligible {
            continue;
        }
        if let Some(filter) = &options.sources
            && !filter.contains(&l.id)
        {
            continue;
        }
        let mut probs = Vec::new();
        let mut laid = layout.line(
            &MacroDialogueLine::from_doc_line(l),
            li,
            LineOptions {
                chars: compiled.chars,
                kara_ok,
                ..LineOptions::default()
            },
            &mut probs,
        );
        if typesetting {
            place_typesetting_line(&mut laid);
        }
        lines.push(laid);
        layout_problems.push(probs);
        run.sources.push(l.id);
    }

    let play_res_x = layout.res_x();
    let play_res_y = layout.res_y();
    let x_factor = layout.x_factor();
    let mut added_styles_map: BTreeMap<String, Vec<Vec<u8>>> = BTreeMap::new();
    for l in &lines {
        for fu in &l.furi {
            if let Some(fields) = layout.added_style(&fu.style) {
                added_styles_map
                    .entry(fu.style.clone())
                    .or_insert_with(|| fields.iter().map(|s| s.as_bytes().to_vec()).collect());
            }
        }
    }
    drop(layout);

    let extents_mutex = Mutex::new(extents);
    let nanos: Vec<AtomicI64> = (0..compiled.emits.len())
        .map(|_| AtomicI64::new(0))
        .collect();
    let counts: Vec<AtomicUsize> = (0..compiled.emits.len())
        .map(|_| AtomicUsize::new(0))
        .collect();
    let lua_stopped = AtomicBool::new(false);
    let audio_sig = if compiled.audio {
        options
            .audio
            .as_ref()
            .map_or_else(|| "none".to_owned(), |a| a.identity.clone())
    } else {
        String::new()
    };
    let audio_port = options.audio.as_ref().map(|a| a.port);
    if let Some(p) = options.progress {
        p.total.store(lines.len(), Ordering::Relaxed);
    }

    let stop_flag = options.progress.map(|p| &*p.stop);
    let is_stopped = || {
        lua_stopped.load(Ordering::SeqCst) || stop_flag.is_some_and(|s| s.load(Ordering::Relaxed))
    };

    let mut per_line_out: Vec<Mutex<(Vec<Generated>, Vec<NodeEffectProblem>)>> = (0..lines.len())
        .map(|_| Mutex::new((Vec::new(), Vec::new())))
        .collect();
    let trace_slot = Mutex::new(options.trace.take());

    let cache_run = options
        .cache
        .map_or(0, |cache| cache.runs.fetch_add(1, Ordering::Relaxed) + 1);
    let run_one = |i: usize| {
        if is_stopped() {
            return;
        }
        let init_probs: Vec<NodeEffectProblem> = layout_problems[i]
            .iter()
            .map(|msg| NodeEffectProblem {
                node: String::new(),
                line: Some(lines[i].macro_line.id),
                message: msg.clone(),
                severity: ProblemSeverity::Error,
            })
            .collect();
        let mut line_trace = if i == 0 {
            trace_slot.lock().ok().and_then(|mut g| g.take())
        } else {
            None
        };
        let mut eval = Evaluator::new(
            &compiled,
            &lines[i],
            name,
            graph.seed,
            options.lua,
            audio_port,
            options.glyphs,
            &extents_mutex,
            play_res_x,
            play_res_y,
            x_factor,
            stop_flag,
            &lua_stopped,
            init_probs,
            line_trace.as_deref_mut(),
        );
        let line_seed = options.line_seeds.get(&lines[i].macro_line.id).copied();
        eval.line_seed = line_seed;
        let mut generated = Vec::new();
        for k in 0..compiled.emits.len() {
            if lua_stopped.load(Ordering::SeqCst) {
                break;
            }
            let t0 = Instant::now();
            let mut out = Vec::new();
            let key = options.cache.map(|_| {
                cache_key(
                    &compiled,
                    k,
                    &lines[i],
                    name,
                    &audio_sig,
                    typesetting,
                    line_seed,
                )
            });
            let mut cached = false;
            if let (Some(cache), Some(kstr)) = (options.cache, &key)
                && let Ok(mut guard) = cache.lines.lock()
                && let Some(entry) = guard.get_mut(kstr)
            {
                entry.last_run = cache_run;
                for (ord, line) in &entry.lines {
                    out.push(Generated {
                        key: ord.clone(),
                        line: line.clone(),
                    });
                }
                cached = true;
            }
            if !cached {
                let before_probs = eval.problems.out.len();
                eval.emit(k, &mut out);
                if let (Some(cache), Some(kstr)) = (options.cache, &key)
                    && eval.problems.out.len() == before_probs
                    && !is_stopped()
                    && let Ok(mut guard) = cache.lines.lock()
                {
                    let lines = out.iter().map(|g| (g.key.clone(), g.line.clone()));
                    let entry = CachedEmit {
                        lines: lines.collect(),
                        last_run: cache_run,
                    };
                    guard.insert(kstr.clone(), entry);
                }
            }
            for g in &mut out {
                g.line.generated_from = lines[i].macro_line.id;
            }
            counts[k].fetch_add(out.len(), Ordering::Relaxed);
            nanos[k].fetch_add(t0.elapsed().as_nanos() as i64, Ordering::Relaxed);
            generated.extend(out);
        }
        generated.sort_by(|a, b| a.key.cmp(&b.key));
        let probs = eval.problems.out;
        if let Some(t) = line_trace
            && let Ok(mut g) = trace_slot.lock()
        {
            *g = Some(t);
        }
        if let Ok(mut slot) = per_line_out[i].lock() {
            *slot = (generated, probs);
        }
        if let Some(p) = options.progress {
            p.done.fetch_add(1, Ordering::Relaxed);
        }
    };

    let mut threads = if options.threads > 0 {
        options.threads
    } else {
        std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
    };
    if !compiled.lua.is_empty() {
        threads = 1;
    }
    threads = threads.min(lines.len());
    if threads <= 1 {
        for i in 0..lines.len() {
            run_one(i);
        }
    } else {
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= lines.len() {
                            break;
                        }
                        run_one(i);
                    }
                });
            }
        });
    }

    if let Some(cache) = options.cache.filter(|_| !is_stopped()) {
        cache.drop_unused(name, cache_run);
    }

    let emits = compiled.emits.iter().filter(|_| options.wants_places);
    let emits = emits.map(|&emit| (&*compiled.nodes[emit].graph.id, loop_nodes(&compiled, emit)));
    let emits: Vec<(&str, Vec<String>)> = emits.collect();
    let mut seen_styles = BTreeSet::new();
    for (i, slot) in per_line_out.iter_mut().enumerate() {
        let (gen_lines, probs) = std::mem::take(slot.get_mut().unwrap());
        for p in probs {
            if !run.problems.contains(&p) {
                run.problems.push(p);
            }
        }
        if !gen_lines.is_empty() {
            run.applied.insert(lines[i].macro_line.id);
        }
        for g in gen_lines {
            let st_name = String::from_utf8_lossy(&g.line.style).into_owned();
            if let Some(fields) = added_styles_map.get(&st_name)
                && seen_styles.insert(st_name)
            {
                run.styles.push(fields.clone());
            }
            if let Some((emit, loops)) = emits.get(number_from(g.key[2])) {
                run.places.push(place_of(&g.key, &lines[i], emit, loops));
            }
            run.lines.push(g.line);
        }
    }
    for (k, &emit_idx) in compiled.emits.iter().enumerate() {
        run.emits.push(NodeEmitSummary {
            node: compiled.nodes[emit_idx].graph.id.clone(),
            lines: counts[k].load(Ordering::Relaxed),
            seconds: nanos[k].load(Ordering::Relaxed) as f64 / 1e9,
        });
    }
    if is_stopped() {
        run.ran = false;
        run.applied.clear();
        run.lines.clear();
        run.places.clear();
        run.styles.clear();
    }
    run.seconds = began.elapsed().as_secs_f64();
    run
}

/// Evaluates the graph stored on `graph_line` inside `document`.
pub fn run_document_graph(
    document: &SubtitleDocument,
    graph_line: LineId,
    options: NodeEffectOptions<'_>,
) -> Result<NodeEffectRun, GraphProblem> {
    for g in document_graphs(document) {
        if g.line != graph_line {
            continue;
        }
        let parsed = g.graph?;
        return Ok(run_node_effect(
            document, &g.name, &g.style, &parsed, options,
        ));
    }
    Err(GraphProblem {
        node: String::new(),
        port: String::new(),
        message: "the Line is not a graph Line".to_owned(),
    })
}

fn same_output(a: &Line, b: &Line) -> bool {
    a.layer.value == b.layer.value
        && a.start.value == b.start.value
        && a.end.value == b.end.value
        && a.style == b.style
        && a.actor == b.actor
        && a.margin_left.value == b.margin_left.value
        && a.margin_right.value == b.margin_right.value
        && a.margin_vertical.value == b.margin_vertical.value
        && a.text == b.text
}

fn apply_typesetting(document: &mut SubtitleDocument, run: &NodeEffectRun) -> bool {
    let sources: BTreeSet<LineId> = run.sources.iter().copied().collect();
    let mut old = BTreeSet::new();
    let mut following: Option<LineId> = None;
    for l in document.lines() {
        if !is_generated_by(l, &run.name) {
            following = sources.contains(&l.id).then_some(l.id);
            continue;
        }
        let owner = (l.generated_from.0 != 0)
            .then_some(l.generated_from)
            .or(following);
        if owner.is_some_and(|id| sources.contains(&id)) {
            old.insert(l.id);
        }
    }
    if old.is_empty() && run.lines.is_empty() {
        return false;
    }
    for fields in &run.styles {
        document.append_style(fields.clone());
    }
    let mut new_after: BTreeMap<LineId, Vec<Arranged<SharedLine>>> = BTreeMap::new();
    for line in &run.lines {
        let new = Arranged::New(SharedLine::new(line.clone()));
        new_after.entry(line.generated_from).or_default().push(new);
    }
    let mut order = Vec::new();
    for l in document.lines() {
        order.push(Arranged::Keep(l.id));
        order.extend(new_after.remove(&l.id).into_iter().flatten());
    }
    if !new_after.is_empty() || !document.arrange_lines(order) {
        return false;
    }
    document.remove_lines_if(|l| old.contains(&l.id));
    document.update_lines(|l| {
        if run.applied.contains(&l.id) && !l.comment {
            let mut next = (**l).clone();
            next.comment = true;
            next.edited = true;
            Some(SharedLine::new(next))
        } else {
            None
        }
    });
    true
}

fn apply_run_lines(
    document: &mut SubtitleDocument,
    run: &NodeEffectRun,
    owners: Option<&NodeEffectRun>,
) -> bool {
    if run.typesetting {
        return apply_typesetting(document, run);
    }
    let mut owner_of: BTreeMap<LineId, LineId> = BTreeMap::new();
    if let Some(ow) = owners {
        let mut used = vec![false; ow.lines.len()];
        for l in document.lines() {
            if !is_generated_by(l, &run.name) || l.generated_from.0 != 0 {
                continue;
            }
            for (k, cand) in ow.lines.iter().enumerate() {
                if !used[k] && same_output(l, cand) {
                    used[k] = true;
                    owner_of.insert(l.id, cand.generated_from);
                    break;
                }
            }
        }
    }
    let sources: BTreeSet<LineId> = run.sources.iter().copied().collect();
    let mut old = BTreeSet::new();
    let mut anchor: Option<LineId> = None;
    for l in document.lines() {
        if !is_generated_by(l, &run.name) {
            continue;
        }
        let source = owner_of.get(&l.id).copied().unwrap_or(l.generated_from);
        if !run.complete && !sources.contains(&source) {
            continue;
        }
        old.insert(l.id);
        if anchor.is_none() {
            anchor = Some(l.id);
        }
    }
    if old.is_empty() && run.lines.is_empty() {
        return false;
    }
    for fields in &run.styles {
        document.append_style(fields.clone());
    }
    let lines: Vec<_> = run.lines.iter().cloned().map(SharedLine::new).collect();
    let inserted = match anchor {
        Some(a) => document.insert_lines_before(a, &lines),
        None => document.append_lines(&lines).is_some(),
    };
    if !inserted && !lines.is_empty() {
        return false;
    }
    document.remove_lines_if(|l| old.contains(&l.id));
    document.update_lines(|l| {
        if run.applied.contains(&l.id) && (!l.comment || l.effect != b"karaoke") {
            let mut next = (**l).clone();
            next.comment = true;
            next.effect = b"karaoke".to_vec();
            next.edited = true;
            Some(SharedLine::new(next))
        } else {
            None
        }
    });
    true
}

/// Applies a completed [`NodeEffectRun`] directly to `document`, stamping missing `PlayRes` when lines were generated.
pub fn apply_node_effect(
    document: &mut SubtitleDocument,
    run: &NodeEffectRun,
    owners: Option<&NodeEffectRun>,
) -> bool {
    if !run.ran || !apply_run_lines(document, run, owners) {
        return false;
    }
    if let Some(res) = run.resolution
        && !run.lines.is_empty()
    {
        stamp_script_resolution(document, res);
    }
    true
}

/// Applies a completed [`NodeEffectRun`] to `session` in a single undoable step.
pub fn apply_node_effect_session(
    session: &mut DocumentSession,
    run: &NodeEffectRun,
    owners: Option<&NodeEffectRun>,
) -> Result<(), CommandRefusal> {
    let cmd = Command::new(
        b"Apply node effect",
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| apply_node_effect(doc, run, owners),
    );
    session.run(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn colour_of_handles_multibyte_utf8_without_panicking() {
        assert_eq!(colour_of(&json!("#日本語")), NodeColour::default());
        assert_eq!(colour_of(&json!("#a日本語")), NodeColour::default());
        assert_eq!(
            colour_of(&json!("#12日本語")),
            NodeColour {
                r: 0x12,
                g: 0,
                b: 0
            }
        );
    }
}
