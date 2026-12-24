use crate::diagnostics::{
    HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity, ReadOnlyReason,
};
use crate::generated_change::{ChangeBlock, MadePlace, SourceTimes, lay_changes};
use crate::graph_scope::GraphScope;
use crate::id::{HssId, derive_line_seed, lua_seed_53};
use crate::includes::{IncludeError, IncludeLimits, IncludeResolver, path_from, resolve_includes};
use crate::model::{
    AssBlock, BlockMeta, EffectBlock, EffectKind, GraphBlock, HssBlock, HssDocument, HssHeader,
    KaraokeBlock, LineBlock, MotionBlock, RUN_ORDER_VERSION, StyleBlock, TemplateBlock,
    TemplateClass, TemplaterKind, TextDirection,
};
use crate::script_paths::{script_path_fits_ass, script_paths_value};
use crate::time::format_hss_number;
use crate::tool_info::srv3_value;
use crate::writer::encode_hss;
use hikari_ass::{
    KARA_FROM_KEY, SaveOptions, ass_line_text, encode_ass, extradata_line, extradata_prefix_text,
    load_ass,
};
use hikari_subtitle::{
    Chunked, DocumentParts, DocumentTime, Extradata, ExtradataEntry, IntField, Line, LineFields,
    LineId, OpaqueRecord, PropertyRecord, Record, Section, SectionKind, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding, TimeField,
};
use sha2::{Digest, Sha256};
use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

pub const EFFECT_FROM_KEY: &[u8] = b"_hikari_from";
pub const SOURCE_STAMP_KEY: &str = "HikariSub Source";

const LRM: &str = "\u{200E}";
const RLM: &str = "\u{200F}";

const V4P_STYLE_FORMAT: &[u8] = b"Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding";
const EVENTS_FORMAT: &[u8] =
    b"Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

/// Error returned while compiling a `.hss` document to ASS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    CannotCompile(Vec<ReadOnlyReason>),
    IncludeResolverRequired,
    Include(IncludeError),
    /// `block` could not make the Lines of `source`.
    Generator {
        block: HssId,
        source: HssId,
        failure: GeneratorFailure,
    },
}

/// Why a template, graph, effect or motion block made no Lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneratorFailure {
    /// It runs Lua that the user has not allowed.
    LuaNotAllowed,
    Stopped,
    /// This version has no tool for the block.
    NotSupported,
    /// It needs frame times, and neither a video nor the block gives them.
    NoFrameTimes,
    /// A field of the block that is missing or holds something the tool can't use.
    Field(String),
    /// The Fluent message id of the tool's own reason.
    Tool(&'static str),
    /// The script's own words.
    Script(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CannotCompile(reasons) => write!(f, "document cannot compile: {reasons:?}"),
            Self::IncludeResolverRequired => {
                f.write_str("document has includes but no IncludeResolver was provided")
            }
            Self::Include(err) => write!(f, "include error: {err}"),
            Self::Generator {
                block,
                source,
                failure,
            } => write!(
                f,
                "[{block}] can't make the lines of [{source}]: {failure:?}"
            ),
        }
    }
}

impl std::error::Error for CompileError {}

impl From<IncludeError> for CompileError {
    fn from(value: IncludeError) -> Self {
        Self::Include(value)
    }
}

/// One ASS event line produced by a [`GeneratorProvider`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedAssLine {
    pub comment: bool,
    pub layer: i64,
    pub start: DocumentTime,
    pub end: DocumentTime,
    pub style: String,
    pub actor: String,
    pub margin_left: i64,
    pub margin_right: i64,
    pub margin_vertical: i64,
    pub effect: String,
    pub text: String,
    pub extradata: Vec<(String, Vec<u8>)>,
    /// Where a change finds the Line again. `None` when its maker can't say.
    pub place: Option<MadePlace>,
}

impl GeneratedAssLine {
    #[must_use]
    pub fn at(self, place: MadePlace) -> Self {
        Self {
            place: Some(place),
            ..self
        }
    }
}

impl From<&Line> for GeneratedAssLine {
    fn from(line: &Line) -> Self {
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let extra = line.extra.iter();
        Self {
            comment: line.comment,
            layer: line.layer.value,
            start: line.start.value,
            end: line.end.value,
            style: text(&line.style),
            actor: text(&line.actor),
            margin_left: line.margin_left.value,
            margin_right: line.margin_right.value,
            margin_vertical: line.margin_vertical.value,
            effect: text(&line.effect),
            text: text(&line.text),
            extradata: extra
                .map(|entry| (text(&entry.key), entry.value.clone()))
                .collect(),
            place: None,
        }
    }
}

/// Generated Lines by their source, and the styles they need that the file doesn't have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeneratedOutput {
    pub lines: BTreeMap<HssId, Vec<GeneratedAssLine>>,
    pub styles: Vec<StyleRecord>,
}

/// What the generators of one compile share.
#[derive(Default)]
pub struct CompileRun {
    shared: Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
    added_styles: Mutex<Vec<StyleRecord>>,
    read_with_changes: Mutex<HashSet<(HssId, HssId)>>,
}

impl CompileRun {
    /// The one `T` of this compile, for work on the whole file that each source needs.
    pub fn shared<T: Any + Default + Send + Sync>(&self) -> Arc<T> {
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = shared
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Arc::new(T::default()));
        Arc::clone(entry)
            .downcast()
            .unwrap_or_else(|_| unreachable!("stored under its own type"))
    }

    /// Adds a style the generated Lines need. The file's own style of that name stays.
    pub fn add_style(&self, style: StyleRecord) {
        let mut added = self
            .added_styles
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !added.iter().any(|known| known.name == style.name) {
            added.push(style);
        }
    }

    /// Tells that the Lines `by` gives for `source` were read back from a compiled ASS, so its changes are in them.
    pub fn changes_are_in(&self, source: &HssId, by: &HssId) {
        let read = self.read_with_changes.lock();
        read.unwrap_or_else(PoisonError::into_inner)
            .insert((source.clone(), by.clone()));
    }

    fn has_changes_in(&self, change: &ChangeBlock) -> bool {
        let read = self.read_with_changes.lock();
        read.unwrap_or_else(PoisonError::into_inner)
            .contains(&(change.source.clone(), change.by.clone()))
    }

    /// The styles added so far, in the order they came.
    pub fn added_styles(&self) -> Vec<StyleRecord> {
        let added = self.added_styles.lock();
        added.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl fmt::Debug for CompileRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompileRun").finish_non_exhaustive()
    }
}

/// Execution context passed to a [`GeneratorProvider`] for one generator invocation.
#[derive(Debug, Clone)]
pub struct GeneratorContext<'a> {
    pub doc: &'a HssDocument,
    /// The included blocks, then the file's own, without styles and comments.
    pub blocks: &'a [HssBlock],
    pub styles: &'a [StyleBlock],
    pub run: &'a CompileRun,
    pub derived_seed: u64,
    pub lua_seed_53: u64,
    pub include_sources_for_aegisub: bool,
    pub forced_only: bool,
    pub no_sdh: bool,
}

/// A file as its generators see it, includes and all.
#[derive(Debug, Clone, Copy)]
pub struct GeneratorFile<'a> {
    pub doc: &'a HssDocument,
    pub styles: &'a [StyleBlock],
    pub blocks: &'a [HssBlock],
}

impl GeneratorContext<'_> {
    /// The seed of a block: its own `seed:`, or the file's.
    pub fn block_seed(&self, own: Option<&HssId>) -> HssId {
        own.cloned().unwrap_or_else(|| self.doc.seed())
    }

    /// Whether a Line is in this version of the file and isn't a comment.
    pub fn shows(&self, line: &LineBlock) -> bool {
        !line.comment && is_exported(line, self.forced_only, self.no_sdh)
    }
}

/// Pure L0 hook for external generators (Lua templates, node graphs, `[effect]`, `[motion]`).
///
/// Returning `Ok(None)` lets `hikari-hss` fall back to built-in compilation for that block.
pub trait GeneratorProvider: Send + Sync {
    /// What the generated Lines of `file` depend on besides the file, for the input hash. Called
    /// before the blocks run.
    fn outside_inputs(&self, _file: &GeneratorFile<'_>) -> Vec<u8> {
        Vec::new()
    }

    /// The Lines that all of a file's templates together make of `karaoke`. They share their Lua
    /// variables, so they run over all of the file's karaoke at once.
    fn run_templates(
        &self,
        _templates: &[&TemplateBlock],
        _karaoke: &KaraokeBlock,
        _ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        Ok(None)
    }

    fn run_graph(
        &self,
        _graph: &GraphBlock,
        _source: &HssBlock,
        _ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        Ok(None)
    }

    fn run_effect(
        &self,
        _effect: &EffectBlock,
        _source: &HssBlock,
        _ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        Ok(None)
    }

    fn run_motion(
        &self,
        _motion: &MotionBlock,
        _source: &HssBlock,
        _ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        Ok(None)
    }
}

/// Built-in provider that defers all generation to native `.hss` compilation.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopGeneratorProvider;

impl GeneratorProvider for NoopGeneratorProvider {}

/// Options controlling `.hss` to ASS compilation.
#[derive(Debug, Clone)]
pub struct CompileOptions<'a> {
    pub include_sources_for_aegisub: bool,
    pub embed_fonts: bool,
    pub forced_only: bool,
    pub no_sdh: bool,
    pub app_version: &'a str,
    pub root_path: &'a str,
    /// The path from the output's folder to the source's folder, empty when they are the same.
    pub source_folder: &'a str,
    pub include_limits: IncludeLimits,
    pub embedded_fonts: &'a [(String, Vec<u8>)],
    pub embedded_graphics: &'a [(String, Vec<u8>)],
}

impl Default for CompileOptions<'_> {
    fn default() -> Self {
        Self {
            include_sources_for_aegisub: false,
            embed_fonts: false,
            forced_only: false,
            no_sdh: false,
            app_version: "0.0.0",
            root_path: "script.hss",
            source_folder: "",
            include_limits: IncludeLimits::default(),
            embedded_fonts: &[],
            embedded_graphics: &[],
        }
    }
}

/// Where a Line of a [`CompiledAss`] comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineSource {
    pub block: HssId,
    /// Whether the Line holds the block's own source for Aegisub, not what the block shows.
    pub is_for_aegisub: bool,
    /// Whether a template, graph, effect or motion block made the Line.
    pub is_generated: bool,
}

/// Output of [`compile_to_ass`].
#[derive(Debug, Clone)]
pub struct CompiledAss {
    pub ass_bytes: Vec<u8>,
    pub document: DocumentParts<Line>,
    /// Where each Line of `document` comes from, in the same order.
    pub sources: Vec<LineSource>,
    pub input_hash: String,
    pub output_hash: String,
    pub diagnostics: Vec<HssDiagnostic>,
    /// The template, graph, effect and motion blocks that no provider ran, in file order.
    pub not_run: Vec<HssId>,
    /// The styles in effect: the included ones, then the file's own.
    pub styles: Vec<StyleBlock>,
}

/// Result of verifying a previously compiled ASS file against a `.hss` source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompiledAssReadBack {
    MissingStamp,
    InputMismatch {
        expected: String,
        found: String,
    },
    OutputEdited {
        expected_output_hash: String,
        actual_output_hash: String,
        generated: GeneratedOutput,
    },
    Valid {
        input_hash: String,
        output_hash: String,
        generated: GeneratedOutput,
    },
}

struct InEffect<'a> {
    styles: Vec<StyleBlock>,
    blocks: Cow<'a, [HssBlock]>,
    diagnostics: Vec<HssDiagnostic>,
}

/// The file's blocks with those of its includes, and the styles that result.
fn in_effect<'a>(
    doc: &'a HssDocument,
    includes: Option<&dyn IncludeResolver>,
    options: &CompileOptions<'_>,
) -> Result<InEffect<'a>, CompileError> {
    if !doc.header.includes.is_empty() {
        let resolver = includes.ok_or(CompileError::IncludeResolverRequired)?;
        let limits = options.include_limits;
        let resolved = resolve_includes(doc, options.root_path, resolver, limits)?;
        return Ok(InEffect {
            styles: resolved.styles,
            blocks: resolved.blocks.into(),
            diagnostics: resolved.diagnostics,
        });
    }
    let mut styles: Vec<StyleBlock> = Vec::new();
    let mut style_pos: HashMap<&str, usize> = HashMap::new();
    for block in &doc.blocks {
        if let HssBlock::Style(style) = block {
            match style_pos.get(style.name.as_str()) {
                Some(&at) => styles[at] = style.clone(),
                None => {
                    style_pos.insert(&style.name, styles.len());
                    styles.push(style.clone());
                }
            }
        }
    }
    let is_kept = |block: &HssBlock| !matches!(block, HssBlock::Style(_) | HssBlock::Comment(_));
    let first = doc.blocks.iter().position(is_kept);
    let in_a_row = &doc.blocks[first.unwrap_or(doc.blocks.len())..];
    let blocks = if in_a_row.iter().all(is_kept) {
        Cow::Borrowed(in_a_row)
    } else {
        in_a_row.iter().filter(|b| is_kept(b)).cloned().collect()
    };
    Ok(InEffect {
        styles,
        blocks,
        diagnostics: Vec::new(),
    })
}

const BLOCKS_WORTH_A_THREAD: usize = 1000;

/// Compiles `doc` (and any transitive includes) into byte-stable ASS output.
pub fn compile_to_ass(
    doc: &HssDocument,
    includes: Option<&dyn IncludeResolver>,
    generators: &dyn GeneratorProvider,
    options: &CompileOptions<'_>,
) -> Result<CompiledAss, CompileError> {
    if !doc.can_compile() {
        return Err(CompileError::CannotCompile(doc.read_only.clone()));
    }

    let InEffect {
        styles,
        blocks,
        diagnostics: include_diags,
    } = in_effect(doc, includes, options)?;

    let outside = generators.outside_inputs(&GeneratorFile {
        doc,
        styles: &styles,
        blocks: &blocks,
    });
    let ass_block = doc.blocks.iter().find_map(|b| match b {
        HssBlock::Ass(a) => Some(a),
        _ => None,
    });
    let run = CompileRun::default();
    let plan = Plan::new(doc, &styles, &blocks, &run, options);
    let templates = &plan.templates;
    let mut events: Vec<PlannedEvent> = Vec::with_capacity(blocks.len());
    let mut not_run: HashSet<HssId> = HashSet::new();
    let mut laying = Laying::new(&plan);

    if options.include_sources_for_aegisub {
        for t in templates {
            events.extend(t.aegisub_lines().into_iter().map(|line| PlannedEvent {
                line,
                source: t.id.clone(),
                generated: false,
                is_for_aegisub: true,
            }));
        }
        for PlacedGraph { graph, .. } in &plan.graphs {
            events.push(PlannedEvent {
                line: graph_as_comment_line(graph),
                source: graph.id.clone(),
                generated: false,
                is_for_aegisub: true,
            });
        }
    }

    let hash_input = || compute_input_hash(doc, &styles, &blocks, &outside, options);
    let mut make_events = || {
        let mut blocks = blocks.iter();
        blocks.try_for_each(|block| {
            plan.events_of(block, generators, &mut events, &mut not_run, &mut laying)
        })
    };
    let input_hash = if blocks.len() < BLOCKS_WORTH_A_THREAD {
        make_events()?;
        hash_input()
    } else {
        std::thread::scope(|scope| -> Result<String, CompileError> {
            let hash = scope.spawn(hash_input);
            make_events()?;
            hash.join()
                .map_err(|panic| std::panic::resume_unwind(panic))
        })?
    };

    let extradata_table = number_lines(&mut events);

    let own_styles: HashSet<&str> = styles.iter().map(|style| style.name.as_str()).collect();
    let mut added_styles = run.added_styles();
    added_styles.retain(|style| !own_styles.contains(&*String::from_utf8_lossy(&style.name)));
    let output_hash = compute_generated_output_hash(&events, &added_styles);

    let mut sections: Vec<Section<Line>> = Vec::new();

    let script_info_records = build_script_info_records(
        &doc.header,
        &styles,
        ass_block,
        templates,
        options,
        &input_hash,
        &output_hash,
    );
    sections.push(Section {
        kind: SectionKind::ScriptInfo,
        header: b"[Script Info]".to_vec(),
        header_span: None,
        records: Chunked::from(script_info_records),
    });

    let mut diagnostics = include_diags;
    let unfit = doc.header.automation.iter();
    let unfit = unfit.filter(|path| !script_path_fits_ass(path));
    diagnostics.extend(unfit.map(|path| HssDiagnostic {
        severity: HssSeverity::Warning,
        pos: HssPosition::default(),
        excerpt: path.clone(),
        kind: HssDiagnosticKind::ScriptPathDoesNotFitAss { path: path.clone() },
    }));

    diagnostics.extend(laying.without_line(&not_run));

    let garbage_records = build_garbage_records(&doc.header, options.source_folder);
    if !garbage_records.is_empty() {
        sections.push(Section {
            kind: SectionKind::Unknown,
            header: b"[Aegisub Project Garbage]".to_vec(),
            header_span: None,
            records: Chunked::from(garbage_records),
        });
    }

    let mut style_records = Vec::with_capacity(styles.len());
    for s in &styles {
        let mut rec = s.to_ass_style_record();
        rec.name = sanitize_ass_field(&rec.name);
        if let Some(first) = rec.fields.get_mut(0) {
            *first = rec.name.clone();
        }
        if let Some(font) = rec.fields.get_mut(1) {
            *font = sanitize_ass_field(font);
            if s.vertical && !font.starts_with(b"@") {
                let mut prefixed = Vec::with_capacity(font.len() + 1);
                prefixed.push(b'@');
                prefixed.extend_from_slice(font);
                *font = prefixed;
            }
        }
        style_records.push(Record::Style(Box::new(rec)));
    }
    let added_styles = added_styles.into_iter();
    style_records.extend(added_styles.map(|style| Record::Style(Box::new(style))));
    sections.push(styles_section(style_records));

    let sources = events.iter().map(|ev| LineSource {
        block: ev.source.clone(),
        is_for_aegisub: ev.is_for_aegisub,
        is_generated: ev.generated,
    });
    let sources = sources.collect();
    sections.push(events_section(events));
    if !extradata_table.is_empty() {
        sections.push(extradata_section(&extradata_table));
    }

    if let Some(ass) = ass_block {
        for section_lines in &ass.sections {
            let Some((first, rest)) = section_lines.split_first() else {
                continue;
            };
            let header = if first.starts_with('[') && first.ends_with(']') {
                first.as_bytes().to_vec()
            } else {
                format!("[{first}]").into_bytes()
            };
            let records: Vec<Record<Line>> = rest
                .iter()
                .map(|line| {
                    Record::Opaque(OpaqueRecord {
                        span: SourceSpan::default(),
                        inserted: Some(line.as_bytes().to_vec().into_boxed_slice()),
                    })
                })
                .collect();
            sections.push(Section {
                kind: SectionKind::Unknown,
                header,
                header_span: None,
                records: Chunked::from(records),
            });
        }
    }

    if options.embed_fonts {
        if !options.embedded_fonts.is_empty() {
            sections.push(build_embedded_section(
                SectionKind::Fonts,
                b"[Fonts]",
                "fontname",
                options.embedded_fonts,
            ));
        }
        if !options.embedded_graphics.is_empty() {
            sections.push(build_embedded_section(
                SectionKind::Graphics,
                b"[Graphics]",
                "filename",
                options.embedded_graphics,
            ));
        }
    }

    let document = ass_document(sections, extradata_table);
    let ass_bytes = encode_ass(&document, SaveOptions::default());

    Ok(CompiledAss {
        ass_bytes,
        document,
        sources,
        input_hash,
        output_hash,
        diagnostics,
        not_run: blocks
            .iter()
            .filter_map(HssBlock::id)
            .filter(|id| not_run.contains(*id))
            .cloned()
            .collect(),
        styles,
    })
}

/// What makes the Lines of each block of a file, for a compile and for the picture.
struct Plan<'a> {
    doc: &'a HssDocument,
    blocks: &'a [HssBlock],
    styles: &'a [StyleBlock],
    style_dirs: HashMap<&'a str, TextDirection>,
    templates: Vec<&'a TemplateBlock>,
    template_seed: Option<u64>,
    graphs: Vec<PlacedGraph<'a>>,
    effect_by_source: HashMap<&'a HssId, &'a EffectBlock>,
    motion_by_source: HashMap<&'a HssId, &'a MotionBlock>,
    data_by_line: HashMap<&'a HssId, Vec<&'a crate::model::AssExtraDataEntry>>,
    changes: HashMap<&'a HssId, Vec<&'a ChangeBlock>>,
    doc_seed: HssId,
    run: &'a CompileRun,
    options: &'a CompileOptions<'a>,
}

impl<'a> Plan<'a> {
    fn new(
        doc: &'a HssDocument,
        styles: &'a [StyleBlock],
        blocks: &'a [HssBlock],
        run: &'a CompileRun,
        options: &'a CompileOptions<'a>,
    ) -> Self {
        let mut plan = Self {
            doc,
            blocks,
            styles,
            style_dirs: styles
                .iter()
                .map(|s| (s.name.as_str(), s.direction))
                .collect(),
            templates: Vec::new(),
            template_seed: None,
            graphs: Vec::new(),
            effect_by_source: HashMap::new(),
            motion_by_source: HashMap::new(),
            data_by_line: HashMap::new(),
            changes: HashMap::new(),
            doc_seed: doc.seed(),
            run,
            options,
        };
        for block in blocks {
            match block {
                HssBlock::Template(template) => plan.templates.push(template),
                HssBlock::Graph(graph) => plan.graphs.push(PlacedGraph {
                    graph,
                    scope: graph.scope(),
                }),
                HssBlock::Effect(effect) => {
                    for source in &effect.sources {
                        plan.effect_by_source.entry(source).or_insert(effect);
                    }
                }
                HssBlock::Motion(motion) => {
                    for source in &motion.sources {
                        plan.motion_by_source.entry(source).or_insert(motion);
                    }
                }
                HssBlock::Ass(ass) => {
                    for entry in &ass.data {
                        plan.data_by_line
                            .entry(&entry.line_id)
                            .or_default()
                            .push(entry);
                    }
                }
                HssBlock::Change(change) => {
                    let changes = plan.changes.entry(&change.source).or_default();
                    changes.push(change);
                }
                _ => {}
            }
        }
        let karaoke = || sung_blocks(blocks);
        let runs = |t: &&&TemplateBlock| {
            karaoke()
                .any(|k| t.class == TemplateClass::Once || k.shown_styles().any(|s| t.replaces(s)))
        };
        plan.template_seed = plan.templates.iter().find(runs).map(|first| {
            let seed = first.seed.as_ref().unwrap_or(&plan.doc_seed);
            derive_line_seed(seed, &first.id, None)
        });
        plan
    }

    fn context(&self, derived_seed: u64) -> GeneratorContext<'_> {
        GeneratorContext {
            doc: self.doc,
            blocks: self.blocks,
            styles: self.styles,
            run: self.run,
            derived_seed,
            lua_seed_53: lua_seed_53(derived_seed),
            include_sources_for_aegisub: self.options.include_sources_for_aegisub,
            forced_only: self.options.forced_only,
            no_sdh: self.options.no_sdh,
        }
    }

    fn run_graphs(
        &self,
        source: &HssBlock,
        first_event: usize,
        generators: &dyn GeneratorProvider,
        events: &mut Vec<PlannedEvent>,
        not_run: &mut HashSet<HssId>,
        laying: &mut Laying<'_>,
    ) -> Result<(), CompileError> {
        append_matching_graphs(
            source,
            self.graphs_on(source),
            first_event,
            generators,
            &self.style_dirs,
            events,
            not_run,
            laying,
            |graph, source| {
                let seed = graph.seed.as_ref().unwrap_or(&self.doc_seed);
                self.context(derive_line_seed(seed, &graph.id, Some(source)))
            },
        )
    }

    /// The graphs that make Lines of `block`. A Line with an effect or motion has its one maker already.
    fn graphs_on<'b>(&'b self, block: &'b HssBlock) -> impl Iterator<Item = &'b PlacedGraph<'a>> {
        let is_taken = matches!(block, HssBlock::Line(line) if self.has_effect_or_motion(&line.id));
        let graphs = self.graphs.iter().filter(move |_| !is_taken);
        graphs.filter(|graph| graph.scope.runs_on(block))
    }

    fn has_effect_or_motion(&self, source: &HssId) -> bool {
        self.effect_by_source.contains_key(source) || self.motion_by_source.contains_key(source)
    }

    /// Whether a template, graph, effect or motion block makes Lines of `block`.
    fn takes(&self, block: &HssBlock) -> bool {
        let has_graph = || self.graphs_on(block).next().is_some();
        match block {
            HssBlock::Line(line) => {
                !line.comment && (self.has_effect_or_motion(&line.id) || has_graph())
            }
            HssBlock::Karaoke(karaoke) => {
                !karaoke.comment && (self.uses_templates(karaoke) || has_graph())
            }
            _ => false,
        }
    }

    /// The first karaoke also has the Lines of the templates that run once.
    fn running_on<'b>(&'b self, karaoke: &'b KaraokeBlock) -> impl Iterator<Item = &'b HssId> {
        let first = sung_blocks(self.blocks).next();
        let is_first = first.is_some_and(|k| k.id == karaoke.id);
        let runs = move |t: &&&TemplateBlock| {
            (is_first && t.class == TemplateClass::Once)
                || karaoke.shown_styles().any(|s| t.replaces(s))
        };
        self.templates.iter().filter(runs).map(|t| &t.id)
    }

    fn uses_templates(&self, karaoke: &KaraokeBlock) -> bool {
        self.running_on(karaoke).next().is_some()
    }

    fn events_of(
        &self,
        block: &HssBlock,
        generators: &dyn GeneratorProvider,
        events: &mut Vec<PlannedEvent>,
        not_run: &mut HashSet<HssId>,
        laying: &mut Laying<'_>,
    ) -> Result<(), CompileError> {
        match block {
            HssBlock::Line(line) => {
                if !is_exported(line, self.options.forced_only, self.options.no_sdh) {
                    laying.leave_out(&line.id);
                    return Ok(());
                }
                let first_event = events.len();
                if let Some(effect) = self.effect_by_source.get(&line.id) {
                    let seed_ref = effect.seed.as_ref().unwrap_or(&self.doc_seed);
                    let derived = derive_line_seed(seed_ref, &effect.id, Some(&line.id));
                    let ctx = self.context(derived);
                    if let Some(gen_lines) = generators.run_effect(effect, block, &ctx)? {
                        let mapped = map_generated_lines(
                            laying.lay(gen_lines, block),
                            EFFECT_FROM_KEY,
                            &line.id,
                            &self.style_dirs,
                        );
                        match effect.kind {
                            EffectKind::Layers => {
                                events.extend(mapped);
                                events.push(PlannedEvent {
                                    line: build_ass_line(
                                        line,
                                        &self.style_dirs,
                                        self.data_by_line
                                            .get(&line.id)
                                            .map(Vec::as_slice)
                                            .unwrap_or(&[]),
                                        self.options.include_sources_for_aegisub,
                                    ),
                                    source: line.id.clone(),
                                    generated: false,
                                    is_for_aegisub: false,
                                });
                            }
                            EffectKind::Gradient | EffectKind::Frames | EffectKind::Other(_) => {
                                events.extend(mapped);
                            }
                        }
                        return Ok(());
                    }
                    not_run.insert(effect.id.clone());
                }

                if let Some(motion) = self.motion_by_source.get(&line.id) {
                    let derived = derive_line_seed(&self.doc_seed, &motion.id, Some(&line.id));
                    let ctx = self.context(derived);
                    if let Some(gen_lines) = generators.run_motion(motion, block, &ctx)? {
                        events.extend(map_generated_lines(
                            laying.lay(gen_lines, block),
                            EFFECT_FROM_KEY,
                            &line.id,
                            &self.style_dirs,
                        ));
                        return Ok(());
                    }
                    not_run.insert(motion.id.clone());
                }

                events.push(PlannedEvent {
                    line: build_ass_line(
                        line,
                        &self.style_dirs,
                        self.data_by_line
                            .get(&line.id)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                        self.options.include_sources_for_aegisub,
                    ),
                    source: line.id.clone(),
                    generated: false,
                    is_for_aegisub: false,
                });

                self.run_graphs(block, first_event, generators, events, not_run, laying)?;
            }
            HssBlock::Karaoke(kara) => {
                if self.options.forced_only {
                    laying.leave_out(&kara.id);
                    return Ok(());
                }
                if self.options.include_sources_for_aegisub {
                    events.push(PlannedEvent {
                        line: karaoke_as_source_comment(kara),
                        source: kara.id.clone(),
                        generated: false,
                        is_for_aegisub: true,
                    });
                }
                if kara.comment {
                    return Ok(());
                }
                let first_event = events.len();

                let made = match self.template_seed.filter(|_| self.uses_templates(kara)) {
                    Some(seed) => {
                        generators.run_templates(&self.templates, kara, &self.context(seed))?
                    }
                    None => None,
                };
                let is_made = made.is_some();
                if let Some(lines) = made {
                    events.extend(map_generated_lines(
                        laying.lay(lines, block),
                        KARA_FROM_KEY,
                        &kara.id,
                        &self.style_dirs,
                    ));
                } else {
                    not_run.extend(self.running_on(kara).cloned());
                }
                for (style, line) in compile_karaoke_builtin(kara, &self.style_dirs) {
                    if !is_made || !self.templates.iter().any(|t| t.replaces(style)) {
                        events.push(PlannedEvent {
                            line,
                            source: kara.id.clone(),
                            generated: false,
                            is_for_aegisub: false,
                        });
                    }
                }

                self.run_graphs(block, first_event, generators, events, not_run, laying)?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Each block of `doc` itself that others make Lines of, with those others. Templates run together, so a karaoke
/// block has all of them.
pub fn line_makers(doc: &HssDocument) -> Vec<(HssId, Vec<HssId>)> {
    let (run, options) = (CompileRun::default(), CompileOptions::default());
    let plan = Plan::new(doc, &[], &doc.blocks, &run, &options);
    let makers_of = |source: &HssBlock| {
        let id = source.id()?;
        let effect = plan.effect_by_source.get(id).map(|effect| &effect.id);
        let motion = plan.motion_by_source.get(id).map(|motion| &motion.id);
        let graphs = plan
            .graphs
            .iter()
            .filter(|graph| graph.scope.runs_on(source));
        let templates = match source {
            HssBlock::Karaoke(karaoke) if plan.uses_templates(karaoke) => &plan.templates[..],
            _ => &[],
        };
        let is_line = matches!(source, HssBlock::Line(_));
        let own = effect.or(motion).filter(|_| is_line).into_iter();
        let shared = templates.iter().map(|template| &template.id);
        let shared = shared.chain(graphs.map(|graph| &graph.graph.id));
        Some((id.clone(), own.chain(shared).cloned().collect()))
    };
    let sources = doc.blocks.iter().filter(|block| plan.takes(block));
    sources.filter_map(makers_of).collect()
}

fn sung_blocks(blocks: &[HssBlock]) -> impl Iterator<Item = &KaraokeBlock> {
    blocks.iter().filter_map(|block| match block {
        HssBlock::Karaoke(karaoke) if !karaoke.comment => Some(karaoke),
        _ => None,
    })
}

/// What one source of an open file shows in place of itself or beside itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceLines {
    pub lines: Vec<GeneratedAssLine>,
    /// How many of `lines` come before the source's own Line, when that still shows.
    pub before_own: Option<usize>,
    /// Where each of `lines` comes from.
    pub origins: Vec<GeneratedOrigin>,
    /// The made Lines that a change removes, by number, with the change.
    pub removed: Vec<(usize, HssId)>,
    /// The changes that are in Lines read back from a compiled ASS, so that nobody can say in which.
    pub read_with: Vec<HssId>,
}

/// Which made Line of a source a generated Line is, and the change that is laid over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedOrigin {
    /// Its number among the Lines that all blocks made of the source, in the order they were asked, from 0.
    pub made: usize,
    pub change: Option<HssId>,
}

/// The part of a file that the Lines of one source are made from, besides the styles, the header,
/// the templates and the graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadeFrom {
    /// The source with its effect and motion blocks.
    Source,
    /// Every karaoke block: templates run once for all of them and share their variables.
    Karaoke,
    File,
}

/// What the blocks of an open file make Lines from. It makes the Lines of one source at a time,
/// without an ASS.
#[derive(Debug)]
pub struct LiveBlocks {
    doc: HssDocument,
    styles: Vec<StyleBlock>,
    blocks: Vec<HssBlock>,
    /// The same blocks without their comments and places in the file, to compare.
    bare_header: HssHeader,
    bare_styles: Vec<StyleBlock>,
    bare: Vec<HssBlock>,
}

impl LiveBlocks {
    pub fn new(
        doc: HssDocument,
        includes: Option<&dyn IncludeResolver>,
        options: &CompileOptions<'_>,
    ) -> Result<Self, CompileError> {
        if !doc.can_compile() {
            return Err(CompileError::CannotCompile(doc.read_only.clone()));
        }
        let InEffect { styles, blocks, .. } = in_effect(&doc, includes, options)?;
        let blocks = blocks.into_owned();
        let mut bare = blocks.clone();
        for meta in bare.iter_mut().filter_map(HssBlock::meta_mut) {
            *meta = BlockMeta::default();
        }
        let mut bare_styles = styles.clone();
        for style in &mut bare_styles {
            style.meta = BlockMeta::default();
        }
        let bare_header = HssHeader {
            meta: BlockMeta::default(),
            ..doc.header.clone()
        };
        Ok(Self {
            doc,
            styles,
            blocks,
            bare_header,
            bare_styles,
            bare,
        })
    }

    pub fn file(&self) -> GeneratorFile<'_> {
        GeneratorFile {
            doc: &self.doc,
            styles: &self.styles,
            blocks: &self.blocks,
        }
    }

    /// Whether everything but the sources, their changes and their effect and motion blocks is the same.
    pub fn has_same_setup(&self, other: &Self) -> bool {
        self.bare_header == other.bare_header
            && self.bare_styles == other.bare_styles
            && shared_blocks(&self.bare).eq(shared_blocks(&other.bare))
    }

    pub fn has_same_karaoke(&self, other: &Self) -> bool {
        karaoke_blocks(&self.bare).eq(karaoke_blocks(&other.bare))
    }

    pub fn has_same_blocks(&self, other: &Self) -> bool {
        made_from_blocks(&self.bare).eq(made_from_blocks(&other.bare))
    }

    /// The effects with several sources of which one is not the same.
    pub fn effects_with_changed_sources(&self, other: &Self) -> HashSet<&HssId> {
        let effects = || {
            let blocks = self.bare.iter();
            blocks.filter_map(|block| match block {
                HssBlock::Effect(effect) if effect.sources.len() > 1 => Some(effect),
                _ => None,
            })
        };
        let sources: HashSet<&HssId> = effects().flat_map(|effect| &effect.sources).collect();
        if sources.is_empty() {
            return HashSet::new();
        }
        let [now, before] = [self, other].map(|file| blocks_by_id(&file.bare, &sources));
        effects()
            .filter(|effect| {
                effect
                    .sources
                    .iter()
                    .any(|id| now.get(id) != before.get(id))
            })
            .map(|effect| &effect.id)
            .collect()
    }

    pub fn maker<'a>(
        &'a self,
        run: &'a CompileRun,
        options: &'a CompileOptions<'a>,
    ) -> LineMaker<'a> {
        LineMaker {
            plan: Plan::new(&self.doc, &self.styles, &self.blocks, run, options),
            bare: Plan::new(&self.doc, &self.bare_styles, &self.bare, run, options),
        }
    }
}

fn blocks_by_id<'a>(
    blocks: &'a [HssBlock],
    wanted: &HashSet<&HssId>,
) -> HashMap<&'a HssId, &'a HssBlock> {
    let mut found = HashMap::new();
    for block in blocks {
        if let Some(id) = block.id().filter(|id| wanted.contains(id)) {
            found.entry(id).or_insert(block);
        }
    }
    found
}

fn shared_blocks(blocks: &[HssBlock]) -> impl Iterator<Item = &HssBlock> {
    blocks.iter().filter(|block| {
        matches!(
            block,
            HssBlock::Template(_) | HssBlock::Graph(_) | HssBlock::Ass(_)
        )
    })
}

/// All but the changes, which are laid over what the others make.
fn made_from_blocks(blocks: &[HssBlock]) -> impl Iterator<Item = &HssBlock> {
    let blocks = blocks.iter();
    blocks.filter(|block| !matches!(block, HssBlock::Change(_)))
}

fn karaoke_blocks(blocks: &[HssBlock]) -> impl Iterator<Item = &HssBlock> {
    let blocks = blocks.iter();
    blocks.filter(|block| matches!(block, HssBlock::Karaoke(_)))
}

/// Makes the Lines of the sources of [`LiveBlocks`].
pub struct LineMaker<'a> {
    plan: Plan<'a>,
    bare: Plan<'a>,
}

/// A block that others make Lines of.
#[derive(Clone)]
pub struct LiveSource<'a> {
    pub id: &'a HssId,
    block: &'a HssBlock,
    /// The block, its effect and its motion without their comments and places, to compare.
    pub bare: (
        &'a HssBlock,
        Option<&'a EffectBlock>,
        Option<&'a MotionBlock>,
    ),
    /// Its changes, without their comments and places.
    pub changes: Vec<&'a ChangeBlock>,
}

impl<'a> LineMaker<'a> {
    /// The blocks that others make Lines of, in file order.
    pub fn sources(&self) -> impl Iterator<Item = LiveSource<'a>> {
        let blocks = self.plan.blocks.iter().zip(self.bare.blocks);
        blocks
            .filter(|(block, _)| self.plan.takes(block))
            .filter_map(|(block, bare)| {
                let id = block.id()?;
                let effect = self.bare.effect_by_source.get(id).copied();
                let motion = self.bare.motion_by_source.get(id).copied();
                Some(LiveSource {
                    id,
                    block,
                    bare: (bare, effect, motion),
                    changes: self.bare.changes.get(id).cloned().unwrap_or_default(),
                })
            })
    }

    pub fn made_from(&self, source: &LiveSource<'_>) -> MadeFrom {
        if self.has_graph(source) {
            MadeFrom::File
        } else if matches!(source.block, HssBlock::Karaoke(_)) {
            MadeFrom::Karaoke
        } else {
            MadeFrom::Source
        }
    }

    fn has_graph(&self, source: &LiveSource<'_>) -> bool {
        self.plan.graphs_on(source.block).next().is_some()
    }

    /// Whether some of the source's Lines come from one run for the whole file, not from its own.
    pub fn is_in_a_whole_run(&self, source: &LiveSource<'_>) -> bool {
        let has_templates = || matches!(source.block, HssBlock::Karaoke(karaoke) if self.plan.uses_templates(karaoke));
        self.has_graph(source) || has_templates()
    }

    pub fn make(
        &self,
        source: &LiveSource<'_>,
        generators: &dyn GeneratorProvider,
    ) -> Result<SourceLines, CompileError> {
        let mut events = Vec::new();
        let mut not_run = HashSet::new();
        let mut laying = Laying::new(&self.plan);
        self.plan.events_of(
            source.block,
            generators,
            &mut events,
            &mut not_run,
            &mut laying,
        )?;
        let mut made = SourceLines::default();
        for event in events {
            if event.generated {
                made.lines.push(GeneratedAssLine::from(&event.line));
            } else if !event.is_for_aegisub && !event.line.comment {
                made.before_own.get_or_insert(made.lines.len());
            }
        }
        made.origins = laying.lines;
        made.removed = laying.removed;
        made.read_with = laying.read_with;
        Ok(made)
    }
}

/// Gives the events their ids, and returns the table of their extradata.
fn number_lines(events: &mut [PlannedEvent]) -> Vec<ExtradataEntry> {
    let mut extradata_table: Vec<ExtradataEntry> = Vec::new();
    let mut extradata_lookup: HashMap<(Vec<u8>, Vec<u8>), u32> = HashMap::new();
    let mut next_extra_id = 1u32;

    for (line_id, ev) in (1u64..).zip(events) {
        ev.line.id = LineId(line_id);

        if !ev.line.extra.is_empty() {
            let mut ids = Vec::with_capacity(ev.line.extra.len());
            let mut seen_on_line: HashSet<u32> = HashSet::new();
            for extra in &ev.line.extra {
                let key = (extra.key.clone(), extra.value.clone());
                let id = if let Some(&existing) = extradata_lookup.get(&key) {
                    existing
                } else {
                    let assigned = next_extra_id;
                    next_extra_id += 1;
                    extradata_lookup.insert(key, assigned);
                    extradata_table.push(ExtradataEntry {
                        id: assigned,
                        data: extra.clone(),
                    });
                    assigned
                };
                if seen_on_line.insert(id) {
                    ids.push(id);
                }
            }
            ids.sort_unstable();
            ev.line.extradata_ids = ids;
        }
    }
    extradata_table
}

fn styles_section(styles: impl IntoIterator<Item = Record<Line>>) -> Section<Line> {
    let format = Record::Opaque(OpaqueRecord {
        span: SourceSpan::default(),
        inserted: Some(V4P_STYLE_FORMAT.to_vec().into_boxed_slice()),
    });
    let records: Vec<_> = std::iter::once(format).chain(styles).collect();
    Section {
        kind: SectionKind::Styles,
        header: b"[V4+ Styles]".to_vec(),
        header_span: None,
        records: Chunked::from(records),
    }
}

fn events_section(events: Vec<PlannedEvent>) -> Section<Line> {
    let format = Record::Opaque(OpaqueRecord {
        span: SourceSpan::default(),
        inserted: Some(EVENTS_FORMAT.to_vec().into_boxed_slice()),
    });
    let lines = events.into_iter().map(|event| Record::Line(event.line));
    Section {
        kind: SectionKind::Events,
        header: b"[Events]".to_vec(),
        header_span: None,
        records: Chunked::from(std::iter::once(format).chain(lines).collect::<Vec<_>>()),
    }
}

fn extradata_section(table: &[ExtradataEntry]) -> Section<Line> {
    let records = table.iter().map(|entry| {
        Record::Opaque(OpaqueRecord {
            span: SourceSpan::default(),
            inserted: Some(extradata_line(entry).into_boxed_slice()),
        })
    });
    Section {
        kind: SectionKind::AegisubExtradata,
        header: b"[Aegisub Extradata]".to_vec(),
        header_span: None,
        records: Chunked::from(records.collect::<Vec<_>>()),
    }
}

fn ass_document(
    sections: Vec<Section<Line>>,
    extradata: Vec<ExtradataEntry>,
) -> DocumentParts<Line> {
    DocumentParts {
        source: Arc::from([]),
        encoding: TextEncoding::Utf8,
        format: SubtitleFormat::Ass,
        next_line_id: sections.iter().map(|s| s.records.len() as u64).sum::<u64>() + 1,
        sections: sections.into(),
        extradata,
        frame_rate: None,
        native: None,
    }
}

/// An ASS of generated Lines, linked to their sources through `link_key`, and their styles.
pub fn encode_generated(generated: &GeneratedOutput, link_key: &[u8]) -> Vec<u8> {
    let lines = generated.lines.iter();
    let mut events: Vec<PlannedEvent> = lines
        .flat_map(|(source, lines)| {
            map_generated_lines(lines.clone(), link_key, source, &HashMap::new())
        })
        .collect();
    let table = number_lines(&mut events);
    let styles = generated.styles.iter().cloned();
    let sections = vec![
        styles_section(styles.map(|style| Record::Style(Box::new(style)))),
        events_section(events),
        extradata_section(&table),
    ];
    encode_ass(&ass_document(sections, table), SaveOptions::default())
}

/// The linked Lines of an ASS by their source, and all of its styles.
pub fn decode_generated(ass: &[u8]) -> GeneratedOutput {
    let loaded = load_ass(ass);
    let mut generated = GeneratedOutput {
        styles: styles_of(&loaded.document),
        ..GeneratedOutput::default()
    };
    for line in loaded.document.lines() {
        if let Some(source) = generated_from(line) {
            let made = as_generated(line, &HashMap::new());
            generated.lines.entry(source).or_default().push(made);
        }
    }
    generated
}

fn styles_of<L: LineFields + Clone>(document: &DocumentParts<L>) -> Vec<StyleRecord> {
    let records = document.sections.iter().flat_map(|s| s.records.iter());
    records
        .filter_map(|record| match record {
            Record::Style(style) => {
                let fields = style.fields.iter().skip(1).cloned();
                Some(StyleRecord {
                    name: style.name.clone(),
                    fields: std::iter::once(style.name.clone()).chain(fields).collect(),
                    inserted: true,
                    edited: true,
                    ..StyleRecord::default()
                })
            }
            _ => None,
        })
        .collect()
}

fn generated_from(line: &impl LineFields) -> Option<HssId> {
    line.extra().find_map(|(key, value)| {
        let is_link = key == KARA_FROM_KEY || key == EFFECT_FROM_KEY;
        is_link
            .then(|| parse_generated_link_source(value))
            .flatten()
    })
}

fn as_generated(
    line: &impl LineFields,
    directions: &HashMap<String, TextDirection>,
) -> GeneratedAssLine {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let v = line.view();
    let style = text(v.style);
    let direction = directions.get(&style).copied().unwrap_or_default();
    GeneratedAssLine {
        comment: v.comment,
        layer: v.layer,
        start: v.start,
        end: v.end,
        style,
        actor: text(v.actor),
        margin_left: v.margin_left,
        margin_right: v.margin_right,
        margin_vertical: v.margin_vertical,
        effect: text(v.effect),
        text: without_direction_marks(&text(v.text), direction),
        extradata: line
            .extra()
            .map(|(key, value)| (text(key), value.to_vec()))
            .collect(),
        place: None,
    }
}

fn stamp_of<L: LineFields + Clone>(document: &DocumentParts<L>) -> Option<(&str, &str)> {
    let stamp = document.script_info(SOURCE_STAMP_KEY.as_bytes())?;
    let mut parts = std::str::from_utf8(stamp).ok()?.split_whitespace();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(input), Some(output), None) => Some((input, output)),
        _ => None,
    }
}

/// The generated Lines of `document`, and the hash of them.
fn generated_lines_in<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    directions: &HashMap<String, TextDirection>,
) -> (BTreeMap<HssId, Vec<GeneratedAssLine>>, Sha256) {
    let mut hasher = Sha256::new();
    let mut lines: BTreeMap<HssId, Vec<GeneratedAssLine>> = BTreeMap::new();
    for line in document.lines() {
        let Some(source) = generated_from(line) else {
            continue;
        };
        let v = line.view();
        let prefix = extradata_prefix_text(v.extradata_ids);
        let mut rendered = Vec::new();
        ass_line_text(line, &v, &prefix, &mut rendered);
        rendered.push(b'\n');
        hasher.update(&rendered);
        let made = as_generated(line, directions);
        lines.entry(source).or_default().push(made);
    }
    (lines, hasher)
}

/// Whether the generated Lines of a compiled ASS are other ones than its stamp says.
pub fn has_changed_generated_lines(ass: &[u8]) -> bool {
    let document = load_ass(ass).document;
    let Some((_, stamped)) = stamp_of(&document) else {
        return false;
    };
    let (_, lines) = generated_lines_in(&document, &HashMap::new());
    let styles = styles_of(&document);
    let is_stamped = |first_added: usize| {
        let mut hasher = lines.clone();
        hash_added_styles(&mut hasher, &styles[first_added..]);
        hex_lower(&hasher.finalize()) == stamped
    };
    !(0..=styles.len()).rev().any(is_stamped)
}

/// `ass` without the line that names its source.
pub fn without_source_stamp(ass: &[u8]) -> Vec<u8> {
    let is_stamp = |line: &&[u8]| {
        let key = line.strip_prefix(SOURCE_STAMP_KEY.as_bytes());
        key.is_some_and(|rest| rest.starts_with(b":"))
    };
    let mut lines = ass.split_inclusive(|byte| *byte == b'\n');
    let before: Vec<&[u8]> = lines.by_ref().take_while(|line| !is_stamp(line)).collect();
    before.into_iter().chain(lines).flatten().copied().collect()
}

/// Verifies a previously compiled ASS file against `doc` via its `HikariSub Source:` stamp
/// and splits generated Lines by their `_hikari_kara_from` / `_hikari_from` extradata links. They
/// are as their generators made them, without compile's direction marks.
pub fn verify_compiled_ass(
    doc: &HssDocument,
    includes: Option<&dyn IncludeResolver>,
    compiled_ass: &[u8],
    generators: &dyn GeneratorProvider,
    options: &CompileOptions<'_>,
) -> Result<CompiledAssReadBack, CompileError> {
    if !doc.can_compile() {
        return Err(CompileError::CannotCompile(doc.read_only.clone()));
    }

    let InEffect { styles, blocks, .. } = in_effect(doc, includes, options)?;
    let outside = generators.outside_inputs(&GeneratorFile {
        doc,
        styles: &styles,
        blocks: &blocks,
    });
    let expected_input_hash = compute_input_hash(doc, &styles, &blocks, &outside, options);
    let loaded = load_ass(compiled_ass);
    let Some((found_in, found_out)) = stamp_of(&loaded.document) else {
        return Ok(CompiledAssReadBack::MissingStamp);
    };
    if found_in != expected_input_hash {
        return Ok(CompiledAssReadBack::InputMismatch {
            expected: expected_input_hash,
            found: found_in.to_owned(),
        });
    }

    let directions = styles
        .iter()
        .map(|style| (style.name.replace(',', ";"), style.direction));
    let own_styles: HashSet<Vec<u8>> = styles
        .iter()
        .map(|style| sanitize_ass_field(style.name.as_bytes()))
        .collect();
    let mut added_styles = styles_of(&loaded.document);
    added_styles.retain(|style| !own_styles.contains(&style.name));
    let (lines, mut hasher) = generated_lines_in(&loaded.document, &directions.collect());
    hash_added_styles(&mut hasher, &added_styles);
    let actual_output_hash = hex_lower(&hasher.finalize());
    let generated = GeneratedOutput {
        lines,
        styles: added_styles,
    };
    if actual_output_hash != found_out {
        return Ok(CompiledAssReadBack::OutputEdited {
            expected_output_hash: found_out.to_owned(),
            actual_output_hash,
            generated,
        });
    }

    Ok(CompiledAssReadBack::Valid {
        input_hash: found_in.to_owned(),
        output_hash: actual_output_hash,
        generated,
    })
}

/// ASS `[Fonts]` / `[Graphics]` 6-bit attachment encoder (`+33` ASCII offset, 80-char lines).
pub fn ass_uu_encode(input: &[u8]) -> Vec<String> {
    let mut encoded = Vec::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let rem = input.len() - i;
        match rem {
            1 => {
                let b0 = input[i];
                encoded.push((b0 >> 2) + 33);
                encoded.push(((b0 & 0x03) << 4) + 33);
                i += 1;
            }
            2 => {
                let b0 = input[i];
                let b1 = input[i + 1];
                encoded.push((b0 >> 2) + 33);
                encoded.push((((b0 & 0x03) << 4) | (b1 >> 4)) + 33);
                encoded.push(((b1 & 0x0f) << 2) + 33);
                i += 2;
            }
            _ => {
                let b0 = input[i];
                let b1 = input[i + 1];
                let b2 = input[i + 2];
                encoded.push((b0 >> 2) + 33);
                encoded.push((((b0 & 0x03) << 4) | (b1 >> 4)) + 33);
                encoded.push((((b1 & 0x0f) << 2) | (b2 >> 6)) + 33);
                encoded.push((b2 & 0x3f) + 33);
                i += 3;
            }
        }
    }

    let mut lines = Vec::with_capacity(encoded.len().div_ceil(80));
    for chunk in encoded.chunks(80) {
        lines.push(String::from_utf8(chunk.to_vec()).expect("ass uuencoding is ASCII"));
    }
    lines
}

/// ASS `[Fonts]` / `[Graphics]` 6-bit attachment decoder (`-33` ASCII offset).
pub fn ass_uu_decode(lines: &[&[u8]]) -> Vec<u8> {
    let total_chars: usize = lines.iter().map(|l| l.len()).sum();
    let mut clean = Vec::with_capacity(total_chars);
    for line in lines {
        for &b in *line {
            if (33..=96).contains(&b) {
                clean.push(b - 33);
            }
        }
    }

    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    let mut i = 0;
    while i < clean.len() {
        let rem = clean.len() - i;
        if rem >= 4 {
            let v0 = clean[i];
            let v1 = clean[i + 1];
            let v2 = clean[i + 2];
            let v3 = clean[i + 3];
            out.push((v0 << 2) | (v1 >> 4));
            out.push(((v1 & 0x0f) << 4) | (v2 >> 2));
            out.push(((v2 & 0x03) << 6) | v3);
            i += 4;
        } else if rem == 3 {
            let v0 = clean[i];
            let v1 = clean[i + 1];
            let v2 = clean[i + 2];
            out.push((v0 << 2) | (v1 >> 4));
            out.push(((v1 & 0x0f) << 4) | (v2 >> 2));
            break;
        } else if rem == 2 {
            let v0 = clean[i];
            let v1 = clean[i + 1];
            out.push((v0 << 2) | (v1 >> 4));
            break;
        } else {
            break;
        }
    }
    out
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

struct PlannedEvent {
    line: Line,
    source: HssId,
    generated: bool,
    is_for_aegisub: bool,
}

fn is_exported(line: &LineBlock, forced_only: bool, no_sdh: bool) -> bool {
    (line.forced || !forced_only) && !(line.sound && no_sdh)
}

fn sanitize_ass_field(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|&b| if b == b',' { b';' } else { b })
        .collect()
}

fn sanitize_ass_str(s: &str) -> Vec<u8> {
    sanitize_ass_field(s.as_bytes())
}

fn direction_mark(direction: TextDirection) -> Option<&'static str> {
    match direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(LRM),
        TextDirection::Rtl => Some(RLM),
    }
}

fn without_direction_marks(text: &str, direction: TextDirection) -> String {
    let Some(mark) = direction_mark(direction) else {
        return text.to_owned();
    };
    let rows = text.split("\\N");
    let rows = rows.map(|row| row.strip_prefix(mark).unwrap_or(row));
    rows.collect::<Vec<_>>().join("\\N")
}

fn apply_direction_marks(text: &str, dir: TextDirection) -> String {
    let Some(mark) = direction_mark(dir) else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(mark);
    let mut rest = text;
    while let Some(idx) = rest.find("\\N") {
        out.push_str(&rest[..idx + 2]);
        out.push_str(mark);
        rest = &rest[idx + 2..];
    }
    out.push_str(rest);
    out
}

fn build_ass_line(
    line: &LineBlock,
    style_dirs: &HashMap<&str, TextDirection>,
    ass_data: &[&crate::model::AssExtraDataEntry],
    include_sources: bool,
) -> Line {
    let dir = style_dirs
        .get(line.style.as_str())
        .copied()
        .unwrap_or(TextDirection::Auto);
    let text = apply_direction_marks(&line.text, dir);

    let mut extradata: Vec<Extradata> = ass_data
        .iter()
        .map(|entry| {
            entry.decode().unwrap_or_else(|| Extradata {
                key: entry.key.as_bytes().to_vec(),
                value: entry.encoded_value.as_bytes().to_vec(),
            })
        })
        .collect();
    if let Some(order) = &line.run_order {
        extradata.push(Extradata {
            key: b"_hikari_tm_order".to_vec(),
            value: format!("{RUN_ORDER_VERSION}{order}").into_bytes(),
        });
    }
    if let Some(plane) = &line.plane {
        extradata.push(Extradata {
            key: b"_aegi_perspective_ambient_plane".to_vec(),
            value: plane.as_bytes().to_vec(),
        });
    }
    if include_sources && let Some(motion_set) = &line.motion_set {
        let mut set = serde_json::Map::new();
        if let Some(original) = &line.motion_original {
            set.insert("originalText".to_owned(), original.as_str().into());
        }
        set.insert("uuid".to_owned(), motion_set.as_str().into());
        extradata.push(Extradata {
            key: b"a-mo".to_vec(),
            value: serde_json::Value::Object(set).to_string().into_bytes(),
        });
    }

    Line {
        id: LineId(0),
        comment: line.comment,
        layer: int_field(line.layer),
        start: time_field(line.start),
        end: time_field(line.end),
        style: sanitize_ass_str(&line.style),
        actor: sanitize_ass_str(&line.actor),
        margin_left: int_field(line.margin_left),
        margin_right: int_field(line.margin_right),
        margin_vertical: int_field(line.margin_vertical),
        effect: sanitize_ass_str(&line.effect),
        text: text.into_bytes(),
        extra: extradata,
        edited: true,
        inserted: true,
        ..Line::default()
    }
}

fn int_field(value: i64) -> IntField {
    IntField {
        lexeme: value.to_string().into_bytes(),
        value,
    }
}

fn time_field(value: DocumentTime) -> TimeField {
    TimeField {
        lexeme: Vec::new(),
        value,
    }
}

fn map_generated_lines(
    lines: Vec<GeneratedAssLine>,
    link_key: &[u8],
    source_id: &HssId,
    style_dirs: &HashMap<&str, TextDirection>,
) -> Vec<PlannedEvent> {
    let link_val = format!("1;{}", source_id.as_str()).into_bytes();
    lines
        .into_iter()
        .map(|g| {
            let dir = style_dirs
                .get(g.style.as_str())
                .copied()
                .unwrap_or(TextDirection::Auto);
            let text = apply_direction_marks(&g.text, dir);
            let mut extradata: Vec<Extradata> = g
                .extradata
                .into_iter()
                .map(|(k, v)| Extradata {
                    key: k.into_bytes(),
                    value: v,
                })
                .collect();
            extradata.retain(|entry| entry.key != KARA_FROM_KEY && entry.key != EFFECT_FROM_KEY);
            extradata.push(Extradata {
                key: link_key.to_vec(),
                value: link_val.clone(),
            });
            PlannedEvent {
                line: Line {
                    id: LineId(0),
                    comment: g.comment,
                    layer: int_field(g.layer),
                    start: time_field(g.start),
                    end: time_field(g.end),
                    style: sanitize_ass_str(&g.style),
                    actor: sanitize_ass_str(&g.actor),
                    margin_left: int_field(g.margin_left),
                    margin_right: int_field(g.margin_right),
                    margin_vertical: int_field(g.margin_vertical),
                    effect: sanitize_ass_str(&g.effect),
                    text: text.into_bytes(),
                    extra: extradata,
                    edited: true,
                    inserted: true,
                    ..Line::default()
                },
                source: source_id.clone(),
                generated: true,
                is_for_aegisub: false,
            }
        })
        .collect()
}

/// Lays the file's changes over what its blocks make, and keeps where each went.
struct Laying<'a> {
    plan: &'a Plan<'a>,
    made: usize,
    lines: Vec<GeneratedOrigin>,
    removed: Vec<(usize, HssId)>,
    read_with: Vec<HssId>,
    left_out: HashSet<HssId>,
}

impl<'a> Laying<'a> {
    fn new(plan: &'a Plan<'a>) -> Self {
        Self {
            plan,
            made: 0,
            lines: Vec::new(),
            removed: Vec::new(),
            read_with: Vec::new(),
            left_out: HashSet::new(),
        }
    }

    fn leave_out(&mut self, source: &HssId) {
        if self.plan.changes.contains_key(source) {
            self.left_out.insert(source.clone());
        }
    }

    fn lay(&mut self, made: Vec<GeneratedAssLine>, source: &HssBlock) -> Vec<GeneratedAssLine> {
        let before = self.made;
        self.made += made.len();
        let changes = source.id().and_then(|id| self.plan.changes.get(id));
        let Some((changes, times)) = changes.zip(SourceTimes::of(source)) else {
            let origins = (before..self.made).map(|made| GeneratedOrigin { made, change: None });
            self.lines.extend(origins);
            return made;
        };
        let (in_them, changes): (Vec<&ChangeBlock>, Vec<_>) = changes
            .iter()
            .partition(|change| self.plan.run.has_changes_in(change));
        let in_them = in_them.into_iter().map(|change| change.id.clone());
        self.read_with.extend(in_them);
        let laid = lay_changes(&made, times, changes);
        let removed = laid.removed.into_iter();
        self.removed
            .extend(removed.map(|(made, change)| (before + made, change)));
        let lines = laid.lines.into_iter().map(|laid| {
            self.lines.push(GeneratedOrigin {
                made: before + laid.made,
                change: laid.change,
            });
            laid.line
        });
        lines.collect()
    }

    fn without_line(&self, not_run: &HashSet<HssId>) -> Vec<HssDiagnostic> {
        let shown = self.lines.iter().filter_map(|line| line.change.as_ref());
        let removed = self.removed.iter().map(|(_, change)| change);
        let laid: HashSet<&HssId> = shown.chain(removed).chain(&self.read_with).collect();
        let blocks = self.plan.blocks.iter();
        let lost = blocks.filter_map(|block| match block {
            HssBlock::Change(change)
                if !laid.contains(&change.id)
                    && !self.left_out.contains(&change.source)
                    && !not_run.contains(&change.by) =>
            {
                Some(change)
            }
            _ => None,
        });
        let told = lost.map(|change| HssDiagnostic {
            severity: HssSeverity::Warning,
            pos: HssPosition::default(),
            excerpt: change.id.to_string(),
            kind: HssDiagnosticKind::ChangeWithoutLine {
                change: change.id.clone(),
                source: change.source.clone(),
            },
        });
        told.collect()
    }
}

struct PlacedGraph<'a> {
    graph: &'a GraphBlock,
    scope: GraphScope,
}

/// Runs the graphs on `source`, whose own events start at `first_event`. What a graph made Lines from no longer
/// shows, as after Apply in an `.ass`: a Line turns into a comment, and karaoke Lines aren't written.
#[allow(clippy::too_many_arguments)]
fn append_matching_graphs<'a, 'g>(
    source: &HssBlock,
    graphs: impl Iterator<Item = &'g PlacedGraph<'g>>,
    first_event: usize,
    generators: &dyn GeneratorProvider,
    style_dirs: &HashMap<&str, TextDirection>,
    events: &mut Vec<PlannedEvent>,
    not_run: &mut HashSet<HssId>,
    laying: &mut Laying<'_>,
    context: impl Fn(&GraphBlock, &HssId) -> GeneratorContext<'a>,
) -> Result<(), CompileError> {
    let Some(source_id) = source.id() else {
        return Ok(());
    };
    let mut made = Vec::new();
    let mut effective = Vec::new();
    for PlacedGraph { graph, scope } in graphs {
        match generators.run_graph(graph, source, &context(graph, source_id))? {
            Some(lines) if lines.is_empty() => {}
            Some(lines) => {
                effective.push(scope);
                made.extend(map_generated_lines(
                    laying.lay(lines, source),
                    KARA_FROM_KEY,
                    source_id,
                    style_dirs,
                ));
            }
            None => {
                not_run.insert(graph.id.clone());
            }
        }
    }
    let is_replaced = |event: &PlannedEvent| {
        let style = String::from_utf8_lossy(&event.line.style);
        !event.generated
            && !event.is_for_aegisub
            && effective.iter().any(|scope| scope.takes_style(&style))
    };
    let mut own = events.split_off(first_event);
    if matches!(source, HssBlock::Karaoke(_)) {
        own.retain(|event| !is_replaced(event));
    } else {
        for event in &mut own {
            event.line.comment |= is_replaced(event);
        }
    }
    events.extend(own);
    events.extend(made);
    Ok(())
}

impl HssDocument {
    /// The seed of every block that has none of its own.
    pub fn seed(&self) -> HssId {
        let seed = self.header.seed.clone();
        seed.unwrap_or_else(|| HssId::parse("aaaaaaaa").expect("valid default seed"))
    }
}

impl KaraokeBlock {
    /// The Lines it compiles to when no template runs on it: the sung one, its kanji and its translation.
    pub fn plain_lines(&self) -> Vec<Line> {
        let lines = compile_karaoke_builtin(self, &HashMap::new()).into_iter();
        lines.map(|(_, line)| line).collect()
    }

    /// The main line, the kanji line and the translation as Aegisub karaoke Comment Lines.
    pub fn template_sources(&self) -> Vec<Line> {
        let mut lines: Vec<Line> = compile_karaoke_builtin(self, &HashMap::new())
            .into_iter()
            .map(|(_, line)| Line {
                comment: true,
                effect: b"karaoke".to_vec(),
                extra: Vec::new(),
                ..line
            })
            .collect();
        lines[0].text = self.sung_text().into_bytes();
        if !self.kanji.is_empty() {
            lines[1].text = self.kanji_source_text().into_bytes();
        }
        lines
    }

    fn kanji_line_style(&self) -> &str {
        self.kanji_style.as_deref().unwrap_or(&self.style)
    }

    fn translation_line_style(&self) -> &str {
        self.translation_style.as_deref().unwrap_or(&self.style)
    }

    /// The styles of its [`plain_lines`](Self::plain_lines).
    pub fn shown_styles(&self) -> impl Iterator<Item = &str> {
        let kanji = (!self.kanji.is_empty()).then(|| self.kanji_line_style());
        let translation = self.translation.as_ref();
        let translation = translation.map(|_| self.translation_line_style());
        [Some(self.style.as_str()), kanji, translation]
            .into_iter()
            .flatten()
    }
}

fn compile_karaoke_builtin<'a>(
    kara: &'a KaraokeBlock,
    style_dirs: &HashMap<&str, TextDirection>,
) -> Vec<(&'a str, Line)> {
    let mut out = Vec::new();
    let dir = style_dirs
        .get(kara.style.as_str())
        .copied()
        .unwrap_or(TextDirection::Auto);
    let main_text = apply_direction_marks(&kara.rendered_text(), dir);
    let main = Line {
        id: LineId(0),
        comment: false,
        layer: int_field(kara.layer),
        start: time_field(kara.start),
        end: time_field(kara.end),
        style: sanitize_ass_str(&kara.style),
        actor: sanitize_ass_str(&kara.actor),
        margin_left: int_field(kara.margin_left),
        margin_right: int_field(kara.margin_right),
        margin_vertical: int_field(kara.margin_vertical),
        effect: Vec::new(),
        text: main_text.into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    };
    out.push((kara.style.as_str(), main));

    if !kara.kanji.is_empty() {
        let k_style = kara.kanji_line_style();
        let k_dir = style_dirs
            .get(k_style)
            .copied()
            .unwrap_or(TextDirection::Auto);
        let kanji_text = apply_direction_marks(&kara.rendered_kanji_text(), k_dir);
        let mut extradata = Vec::new();
        if kara.kanji_skip {
            extradata.push(Extradata {
                key: b"_hikari_kanji_skip".to_vec(),
                value: b"1".to_vec(),
            });
        }
        let kanji = Line {
            id: LineId(0),
            comment: false,
            layer: int_field(kara.layer),
            start: time_field(kara.start),
            end: time_field(kara.end),
            style: sanitize_ass_str(k_style),
            actor: sanitize_ass_str(&kara.actor),
            margin_left: int_field(kara.margin_left),
            margin_right: int_field(kara.margin_right),
            margin_vertical: int_field(kara.margin_vertical),
            effect: Vec::new(),
            text: kanji_text.into_bytes(),
            extra: extradata,
            edited: true,
            inserted: true,
            ..Line::default()
        };
        out.push((k_style, kanji));
    }

    if let Some(tr) = &kara.translation {
        let t_style = kara.translation_line_style();
        let t_dir = style_dirs
            .get(t_style)
            .copied()
            .unwrap_or(TextDirection::Auto);
        let tr_text = apply_direction_marks(tr, t_dir);
        let translation = Line {
            id: LineId(0),
            comment: false,
            layer: int_field(kara.layer),
            start: time_field(kara.start),
            end: time_field(kara.end),
            style: sanitize_ass_str(t_style),
            actor: sanitize_ass_str(&kara.actor),
            margin_left: int_field(kara.margin_left),
            margin_right: int_field(kara.margin_right),
            margin_vertical: int_field(kara.margin_vertical),
            effect: Vec::new(),
            text: tr_text.into_bytes(),
            edited: true,
            inserted: true,
            ..Line::default()
        };
        out.push((t_style, translation));
    }

    out
}

fn karaoke_as_source_comment(kara: &KaraokeBlock) -> Line {
    Line {
        id: LineId(0),
        comment: true,
        layer: int_field(kara.layer),
        start: time_field(kara.start),
        end: time_field(kara.end),
        style: sanitize_ass_str(&kara.style),
        actor: sanitize_ass_str(&kara.actor),
        margin_left: int_field(kara.margin_left),
        margin_right: int_field(kara.margin_right),
        margin_vertical: int_field(kara.margin_vertical),
        effect: b"karaoke".to_vec(),
        text: kara.sung_text().into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    }
}

impl TemplateBlock {
    /// The block as Aegisub's template or code Comment Lines, one for each style it selects.
    pub fn aegisub_lines(&self) -> Vec<Line> {
        let styles = match &self.styles[..] {
            [] => &["Default".to_owned()],
            [first, ..] if self.all || self.class == TemplateClass::Once => {
                std::slice::from_ref(first)
            }
            styles => styles,
        };
        let line = |(i, style): (usize, &String)| {
            let name = self.name.as_ref();
            let name = name.map(|name| match i {
                0 => name.clone(),
                _ => format!("{name}-{i}"),
            });
            template_as_comment_line(self, style, name.as_deref())
        };
        styles.iter().enumerate().map(line).collect()
    }
}

fn template_as_comment_line(t: &TemplateBlock, style: &str, name: Option<&str>) -> Line {
    let mut parts = vec![t.kind.as_str(), t.class.as_str()];
    parts.extend(name);
    if t.all || t.styles.is_empty() {
        parts.push("all");
    }
    if t.keeptags {
        parts.push("keeptags");
    }
    if t.notext {
        parts.push("notext");
    }
    if t.noblank {
        parts.push("noblank");
    }
    if t.multi {
        parts.push("multi");
    }
    if t.char_flag {
        parts.push("char");
    }
    if t.nok0 {
        parts.push("nok0");
    }
    if t.keepspace {
        parts.push("keepspace");
    }
    if t.nomerge {
        parts.push("nomerge");
    }
    if t.prefix {
        parts.push("prefix");
    }
    let mut effect = parts.join(" ");
    for lp in &t.loops {
        if let Some(name) = &lp.name {
            effect.push_str(&format!(" loop {name} {}", lp.count));
        } else {
            effect.push_str(&format!(" loop {}", lp.count));
        }
    }
    if let Some(fx) = &t.fx {
        effect.push_str(&format!(" fx {fx}"));
    }
    if let Some(fxg) = &t.fxgroup {
        effect.push_str(&format!(" fxgroup {fxg}"));
    }
    for (word, condition) in [("if", &t.if_cond), ("unless", &t.unless_cond)] {
        if let Some(condition) = condition {
            effect.push_str(&format!(" {word} {condition}"));
        }
    }
    if let Some(extra) = &t.extra {
        effect.push(' ');
        effect.push_str(extra);
    }
    let actor = t.actors.first().map_or("", String::as_str);
    Line {
        id: LineId(0),
        comment: true,
        layer: int_field(t.layer),
        start: time_field(DocumentTime::from_microseconds(0)),
        end: time_field(DocumentTime::from_microseconds(0)),
        style: sanitize_ass_str(style),
        actor: sanitize_ass_str(actor),
        effect: sanitize_ass_str(&effect),
        text: t.body.join(" ").into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    }
}

fn graph_as_comment_line(g: &GraphBlock) -> Line {
    Line {
        id: LineId(0),
        comment: true,
        layer: int_field(0),
        start: time_field(DocumentTime::from_microseconds(0)),
        end: time_field(DocumentTime::from_microseconds(0)),
        style: sanitize_ass_str(g.style.as_deref().unwrap_or("Default")),
        effect: sanitize_ass_str(&format!("graph {}", g.name)),
        text: g
            .body
            .iter()
            .map(|line| line.trim_start())
            .collect::<Vec<_>>()
            .join(" ")
            .into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    }
}

fn push_prop(records: &mut Vec<Record<Line>>, key: &str, value: impl Into<String>) {
    records.push(Record::Property(Box::new(PropertyRecord {
        key: key.as_bytes().to_vec(),
        value: value.into().into_bytes(),
        span: SourceSpan::default(),
        edited: true,
        inserted: true,
    })));
}

fn build_script_info_records(
    h: &HssHeader,
    styles: &[StyleBlock],
    ass_block: Option<&AssBlock>,
    templates: &[&TemplateBlock],
    options: &CompileOptions<'_>,
    input_hash: &str,
    output_hash: &str,
) -> Vec<Record<Line>> {
    let mut records = Vec::new();
    push_prop(&mut records, "ScriptType", "v4.00+");
    if let Some(v) = &h.title {
        push_prop(&mut records, "Title", v.clone());
    }
    if let Some(v) = &h.original_script {
        push_prop(&mut records, "Original Script", v.clone());
    }
    if let Some(v) = &h.original_translation {
        push_prop(&mut records, "Original Translation", v.clone());
    }
    if let Some(v) = &h.original_editing {
        push_prop(&mut records, "Original Editing", v.clone());
    }
    if let Some(v) = &h.original_timing {
        push_prop(&mut records, "Original Timing", v.clone());
    }
    if let Some(v) = &h.synch_point {
        push_prop(&mut records, "Synch Point", v.clone());
    }
    if let Some(v) = &h.updated_by {
        push_prop(&mut records, "Script Updated By", v.clone());
    }
    if let Some(v) = &h.update_details {
        push_prop(&mut records, "Update Details", v.clone());
    }
    if let Some((w, ht)) = h.playres {
        push_prop(&mut records, "PlayResX", w.to_string());
        push_prop(&mut records, "PlayResY", ht.to_string());
    }
    if let Some((w, ht)) = h.layoutres {
        push_prop(&mut records, "LayoutResX", w.to_string());
        push_prop(&mut records, "LayoutResY", ht.to_string());
    }
    if h.wrap != 0 {
        push_prop(&mut records, "WrapStyle", h.wrap.to_string());
    }
    push_prop(
        &mut records,
        "ScaledBorderAndShadow",
        if h.scaled_border { "yes" } else { "no" },
    );
    if let Some(v) = &h.ycbcr {
        push_prop(&mut records, "YCbCr Matrix", v.clone());
    }
    if h.collisions != crate::model::Collisions::Normal {
        push_prop(&mut records, "Collisions", "Reverse");
    }
    if let Some(k) = h.kerning {
        push_prop(&mut records, "Kerning", if k { "yes" } else { "no" });
    }
    if let Some(t) = h.timer {
        push_prop(&mut records, "Timer", format_hss_number(t));
    }
    if let Some((warn, err)) = h.cps {
        push_prop(&mut records, "Hikari CPS Warning", warn.to_string());
        push_prop(&mut records, "Hikari CPS Error", err.to_string());
    }
    if let Some(v) = h.line_length {
        push_prop(&mut records, "Hikari Line Length", v.to_string());
    }
    if let Some(v) = h.max_lines {
        push_prop(&mut records, "Hikari Max Lines", v.to_string());
    }
    if let Some(v) = &h.honya {
        push_prop(
            &mut records,
            "Honya Project",
            path_from(options.source_folder, v),
        );
    }
    if options.include_sources_for_aegisub
        && templates
            .iter()
            .any(|t| t.templater == TemplaterKind::Karaok)
    {
        push_prop(&mut records, "Karaoke Templater", "karaok");
    }
    let srv3 = styles
        .iter()
        .filter_map(|s| srv3_value(&s.name.replace(',', ";"), s));
    for (i, value) in srv3.enumerate() {
        push_prop(&mut records, &format!("Hikari srv3 {}", i + 1), value);
    }
    if let Some(ass) = ass_block {
        for raw in &ass.info {
            if let Some((k, v)) = raw.split_once(':') {
                push_prop(&mut records, k.trim(), v.trim().to_owned());
            } else {
                records.push(Record::Opaque(OpaqueRecord {
                    span: SourceSpan::default(),
                    inserted: Some(raw.as_bytes().to_vec().into_boxed_slice()),
                }));
            }
        }
    }
    push_prop(
        &mut records,
        SOURCE_STAMP_KEY,
        format!("{input_hash} {output_hash}"),
    );
    records
}

fn build_garbage_records(h: &HssHeader, source_folder: &str) -> Vec<Record<Line>> {
    let from_output = |path: &String| path_from(source_folder, path);
    let mut records = Vec::new();
    if let Some(v) = &h.video {
        push_prop(&mut records, "Video File", from_output(v));
    }
    if let Some(v) = &h.audio {
        push_prop(&mut records, "Audio File", from_output(v));
    }
    if let Some(v) = &h.keyframes {
        push_prop(&mut records, "Keyframes File", from_output(v));
    }
    if let Some(v) = &h.timecodes {
        push_prop(&mut records, "Timecodes File", from_output(v));
    }
    if let Some(aspect) = h.video_aspect {
        push_prop(&mut records, "Video AR Mode", "4");
        push_prop(&mut records, "Video AR Value", format_hss_number(aspect));
    }
    if !h.automation.is_empty() {
        let value = script_paths_value(&h.automation, source_folder);
        push_prop(&mut records, "Automation Scripts", value);
    }
    if !h.export_steps.is_empty() {
        push_prop(&mut records, "Export Filters", h.export_steps.join("|"));
    }
    records
}

fn build_embedded_section(
    kind: SectionKind,
    header: &[u8],
    entry_prefix: &str,
    items: &[(String, Vec<u8>)],
) -> Section<Line> {
    let mut records = Vec::new();
    for (name, bytes) in items {
        records.push(Record::Opaque(OpaqueRecord {
            span: SourceSpan::default(),
            inserted: Some(
                format!("{entry_prefix}: {name}")
                    .into_bytes()
                    .into_boxed_slice(),
            ),
        }));
        for line in ass_uu_encode(bytes) {
            records.push(Record::Opaque(OpaqueRecord {
                span: SourceSpan::default(),
                inserted: Some(line.into_bytes().into_boxed_slice()),
            }));
        }
    }
    Section {
        kind,
        header: header.to_vec(),
        header_span: None,
        records: Chunked::from(records),
    }
}

/// The offset that an `include:` gives a motion block, for a hash of the block. Empty without one.
pub fn include_offset_of(block: &HssBlock) -> Vec<u8> {
    match block {
        HssBlock::Motion(motion) if motion.include_offset != DocumentTime::default() => {
            let offset = motion.include_offset.microseconds();
            offset.to_le_bytes().to_vec()
        }
        _ => Vec::new(),
    }
}

fn compute_input_hash(
    doc: &HssDocument,
    styles: &[StyleBlock],
    blocks: &[HssBlock],
    outside: &[u8],
    options: &CompileOptions<'_>,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"hss-compile-v2\0");
    hasher.update(outside);
    hasher.update([0u8]);
    hasher.update(options.app_version.as_bytes());
    hasher.update([0u8]);
    hasher.update(doc.header.engine.to_le_bytes());
    hasher.update([0u8]);
    for req in &doc.header.requires {
        hasher.update(req.as_bytes());
        hasher.update([0u8]);
    }
    hasher.update([u8::from(options.include_sources_for_aegisub)]);
    hasher.update([0u8]);
    hasher.update(encode_hss(doc));
    hasher.update([0u8]);
    for s in styles {
        hasher.update(crate::writer::encode_block(&HssBlock::Style(s.clone())));
        hasher.update([0u8]);
    }
    let mut text = Vec::new();
    for b in blocks {
        text.clear();
        crate::writer::write_block(&mut text, b);
        text.push(0);
        text.extend(include_offset_of(b));
        hasher.update(&text);
    }
    hex_lower(&hasher.finalize())
}

fn hash_added_styles(hasher: &mut Sha256, styles: &[StyleRecord]) {
    for style in styles {
        hasher.update(b"Style: ");
        hasher.update(style.fields.join(&b","[..]));
        hasher.update(b"\n");
    }
}

fn compute_generated_output_hash(events: &[PlannedEvent], added_styles: &[StyleRecord]) -> String {
    let mut hasher = Sha256::new();
    for ev in events {
        if !ev.generated {
            continue;
        }
        let v = ev.line.view();
        let prefix = extradata_prefix_text(v.extradata_ids);
        let mut line_bytes = Vec::new();
        ass_line_text(&ev.line, &v, &prefix, &mut line_bytes);
        line_bytes.push(b'\n');
        hasher.update(&line_bytes);
    }
    hash_added_styles(&mut hasher, added_styles);
    hex_lower(&hasher.finalize())
}

fn parse_generated_link_source(value: &[u8]) -> Option<HssId> {
    let text = std::str::from_utf8(value).ok()?;
    let rest = text.strip_prefix("1;")?;
    HssId::parse(rest.trim()).ok()
}
