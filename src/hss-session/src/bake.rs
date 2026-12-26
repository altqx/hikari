use crate::binding::HssBinding;
use crate::change_follow::note_left_out;
use crate::changes::{changes_in_lines, take_changes};
use crate::edit::{HssEditError, edit_hss};
use crate::effects::release_sources;
use crate::generated::{GeneratedView, SourceState, add_used_styles};
use crate::karaoke::edit_karaoke;
use crate::project::{OriginKind, int_field, shown_style_name, time_field};
use crate::rows::GeneratedLines;
use hikari_ass::KARA_FROM_KEY;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    CURRENT_ENGINE, ChangeBlock, EFFECT_FROM_KEY, GeneratedAssLine, GraphScope, HssBlock,
    HssDocument, HssId, IdError, KaraokeBlock, KaraokeBlockSubtitleExt, TemplateBlock,
    TemplateClass, TextDirection,
};
use hikari_subtitle::{Arranged, Extradata, Line, LineId, LineVisibility, SharedLine};
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneratedEditError {
    NotHss,
    ReadOnly,
    /// An included file has the source, so this file can't change it.
    Included(LineId),
    /// Nothing makes Lines from this Line, or what does made none.
    NothingGenerated(LineId),
    /// The file has no generated Lines that could be baked.
    NothingToBake,
    /// The Lines of this source aren't made for the Document as it is now, so baking could lose some.
    NotMade(HssId),
    /// The block can't say which of its Lines this is, so a change of it alone couldn't be kept.
    NoPlace(LineId),
    Id(IdError),
}

impl From<IdError> for GeneratedEditError {
    fn from(error: IdError) -> Self {
        Self::Id(error)
    }
}

impl From<HssEditError<Infallible>> for GeneratedEditError {
    fn from(error: HssEditError<Infallible>) -> Self {
        match error {
            HssEditError::NotHss | HssEditError::OtherBlocks => Self::NotHss,
            HssEditError::ReadOnly => Self::ReadOnly,
            HssEditError::Edit(never) => match never {},
        }
    }
}

/// The ordinary Lines that generated ones became, by source, in the order they were generated in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baked {
    pub sources: Vec<(LineId, Vec<LineId>)>,
    /// How many sources with generated Lines weren't baked.
    pub left: usize,
}

impl Baked {
    pub fn line_count(&self) -> usize {
        self.sources.iter().map(|(_, lines)| lines.len()).sum()
    }

    pub fn lines_of(&self, source: LineId) -> &[LineId] {
        let found = self.sources.iter().find(|(line, _)| *line == source);
        found.map_or(&[], |(_, lines)| lines)
    }
}

/// The effect or motion block that makes each Line's output: the first effect that names it, else the first motion.
pub(crate) fn generators(hss: &HssDocument) -> HashMap<&HssId, usize> {
    let mut found = HashMap::new();
    let effects = hss.blocks.iter().enumerate().filter_map(|(at, b)| match b {
        HssBlock::Effect(effect) => Some((at, &effect.sources)),
        _ => None,
    });
    let motions = hss.blocks.iter().enumerate().filter_map(|(at, b)| match b {
        HssBlock::Motion(motion) => Some((at, &motion.sources)),
        _ => None,
    });
    for (at, sources) in effects.chain(motions) {
        for source in sources {
            found.entry(source).or_insert(at);
        }
    }
    found
}

fn remove_blocks(hss: &mut HssDocument, removed: &HashSet<usize>) {
    let mut at = 0..;
    hss.blocks
        .retain(|_| at.next().is_none_or(|at| !removed.contains(&at)));
}

/// The Lines that blocks show in, a karaoke block's main one: the file's own and the included ones.
#[derive(Default)]
struct Shown {
    own: HashMap<HssId, LineId>,
    included: HashMap<HssId, LineId>,
}

impl Shown {
    fn of(binding: &HssBinding, document: &SubtitleDocument) -> Self {
        let mut shown = Self::default();
        for line in document.lines() {
            let lines = match binding.origin(line.id).map(|origin| &origin.kind) {
                None | Some(OriginKind::Own { .. } | OriginKind::Karaoke { .. }) => &mut shown.own,
                Some(OriginKind::Included { .. }) => &mut shown.included,
                Some(OriginKind::KaraokePart(_) | OriginKind::Group { .. }) => continue,
            };
            if let Some(id) = binding.hss_id(line.id) {
                lines.entry(id).or_insert(line.id);
            }
        }
        shown
    }
}

fn ids_of(
    binding: &HssBinding,
    sources: &[LineId],
) -> Result<Vec<(LineId, HssId)>, GeneratedEditError> {
    let ids = sources.iter().map(|&line| {
        let id = binding.hss_id(line);
        Ok((line, id.ok_or(GeneratedEditError::NothingGenerated(line))?))
    });
    ids.collect()
}

/// What one bake turns into ordinary Lines.
#[derive(Default)]
struct Plan {
    sources: HashSet<HssId>,
    blocks: HashSet<usize>,
}

struct Planner<'a> {
    hss: &'a HssDocument,
    made: &'a GeneratedView,
    shown: Shown,
    generators: HashMap<&'a HssId, usize>,
}

impl<'a> Planner<'a> {
    fn of(binding: &'a HssBinding, document: &SubtitleDocument, made: &'a GeneratedView) -> Self {
        Self {
            hss: &binding.hss,
            made,
            shown: Shown::of(binding, document),
            generators: generators(&binding.hss),
        }
    }

    /// The Lines the effect of `source` works on together, so they are baked together. Motion works on each by itself.
    fn baked_with(&self, source: &'a HssId) -> (Option<usize>, Vec<&'a HssId>) {
        let Some(&at) = self.generators.get(source) else {
            return (None, vec![source]);
        };
        let HssBlock::Effect(effect) = &self.hss.blocks[at] else {
            return (None, vec![source]);
        };
        let own = effect
            .sources
            .iter()
            .filter(|source| self.generators.get(source) == Some(&at));
        (Some(at), own.collect())
    }

    fn add(
        &self,
        plan: &mut Plan,
        line: LineId,
        source: &'a HssId,
    ) -> Result<(), GeneratedEditError> {
        let (block, mut together) = self.baked_with(source);
        if let Some(&line) = together.iter().find_map(|id| self.shown.included.get(*id)) {
            return Err(GeneratedEditError::Included(line));
        }
        together.retain(|id| self.shown.own.contains_key(*id));
        let is_ready = |id: &HssId| self.made.sources.get(id) == Some(&SourceState::Ready);
        let made = |id: &HssId| self.made.lines.get(id).is_some_and(|made| !made.is_empty());
        let is_source = |id: &HssId| made(id) || self.made.sources.contains_key(id);
        if let Some(&missing) = together.iter().find(|id| is_source(id) && !is_ready(id)) {
            return Err(GeneratedEditError::NotMade(missing.clone()));
        }
        if !together.iter().any(|id| made(id)) {
            return Err(GeneratedEditError::NothingGenerated(line));
        }
        if let Some(&missing) = together.iter().find(|id| !is_ready(id)) {
            return Err(GeneratedEditError::NotMade(missing.clone()));
        }
        plan.sources.extend(together.into_iter().cloned());
        plan.blocks.extend(block);
        Ok(())
    }
}

pub(crate) fn without_direction_marks(text: &str, direction: TextDirection) -> String {
    let mark = match direction {
        TextDirection::Auto => return text.to_owned(),
        TextDirection::Ltr => '\u{200e}',
        TextDirection::Rtl => '\u{200f}',
    };
    let rows = text.split("\\N");
    let rows = rows.map(|row| row.strip_prefix(mark).unwrap_or(row));
    rows.collect::<Vec<_>>().join("\\N")
}

fn baked_line(made: &GeneratedAssLine, source: &Line, direction: TextDirection) -> SharedLine {
    let links = [EFFECT_FROM_KEY, KARA_FROM_KEY];
    let extra = made
        .extradata
        .iter()
        .filter(|(key, _)| !links.contains(&key.as_bytes()))
        .map(|(key, value)| Extradata {
            key: key.as_bytes().to_vec(),
            value: value.clone(),
        });
    let line = Line {
        comment: made.comment,
        layer: int_field(made.layer),
        start: time_field(made.start),
        end: time_field(made.end),
        style: shown_style_name(&made.style).into_bytes().into(),
        actor: made.actor.as_bytes().to_vec(),
        margin_left: int_field(made.margin_left),
        margin_right: int_field(made.margin_right),
        margin_vertical: int_field(made.margin_vertical),
        effect: made.effect.as_bytes().to_vec(),
        text: without_direction_marks(&made.text, direction).into_bytes(),
        ..Line::default()
    }
    .with_extra(extra.collect());
    in_place_of(line, source)
}

/// The templates and graphs that may show Lines in place of karaoke.
#[derive(Default)]
struct KaraokeMakers<'a> {
    templates: Vec<&'a TemplateBlock>,
    graphs: HashMap<&'a HssId, GraphScope>,
    /// The graphs by the Effect field of the Lines they make, for Lines read back from a compiled ASS.
    by_effect: HashMap<String, &'a HssId>,
}

impl<'a> KaraokeMakers<'a> {
    fn of(binding: &'a HssBinding) -> Self {
        let included = binding.included.iter().flat_map(|file| &file.blocks);
        let blocks = binding.hss.blocks.iter();
        let mut makers = Self::default();
        for block in blocks.chain(included.map(|(block, _)| block)) {
            match block {
                HssBlock::Template(template) => makers.templates.push(template),
                HssBlock::Graph(graph) => {
                    let effect = format!("fx {}", graph.name);
                    makers.graphs.insert(&graph.id, graph.scope());
                    makers.by_effect.insert(effect, &graph.id);
                }
                _ => {}
            }
        }
        makers
    }

    /// What `karaoke` shows beside its generated Lines: the Lines in the styles that no template and no graph took.
    /// They come after the first `usize` generated ones, those of the templates.
    fn plain_lines(&self, karaoke: &KaraokeBlock, view: &GeneratedView) -> (usize, Vec<Line>) {
        let shown = view.lines.get(&karaoke.id).map_or(&[][..], Vec::as_slice);
        let made = view.made.get(&karaoke.id);
        let graph_of = |(index, line): (usize, &GeneratedAssLine)| match made {
            Some(made) => self.graphs.get_key_value(made.block_of(index)?),
            None => self
                .graphs
                .get_key_value(*self.by_effect.get(&line.effect)?),
        };
        let of_templates = shown.iter().enumerate();
        let of_templates = of_templates.take_while(|line| graph_of(*line).is_none());
        let of_templates = of_templates.count();
        let calls = made.into_iter().flat_map(|made| made.calls.iter());
        let calls = calls.filter(|call| call.lines.as_ref().is_some_and(|made| !made.is_empty()));
        let calls = calls.filter_map(|call| self.graphs.get_key_value(&call.block));
        let ran: HashMap<_, _> = shown
            .iter()
            .enumerate()
            .filter_map(graph_of)
            .chain(calls)
            .collect();
        let is_taken = |style: &str| {
            self.templates.iter().any(|it| it.replaces(style))
                || ran.values().any(|graph| graph.takes_style(style))
        };
        let lines = karaoke
            .plain_subtitle_lines()
            .into_iter()
            .zip(karaoke.shown_styles());
        let shown = lines.filter(|(_, style)| !is_taken(style));
        (of_templates, shown.map(|(line, _)| line).collect())
    }
}

/// The Lines to put beside a source, with whether a block made each.
type Beside = Vec<(SharedLine, bool)>;

fn in_place_of(line: Line, source: &Line) -> SharedLine {
    let mut out = Line {
        group: source.group,
        details: source.details.clone(),
        visibility: if source.is_in_closed_group() {
            LineVisibility::Hidden
        } else {
            LineVisibility::Visible
        },
        edited: true,
        inserted: true,
        ..line
    };
    out.set_outer_groups(source.outer_groups().to_vec());
    SharedLine::new(out)
}

fn apply(
    document: &mut SubtitleDocument,
    view: &GeneratedView,
    plan: &Plan,
) -> Result<Baked, GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let lines = Shown::of(binding, document).own;
    let direction_of = binding.directions();
    let karaoke_makers = KaraokeMakers::of(binding);
    let mut before = HashMap::new();
    let mut after = HashMap::new();
    let mut replaced = Vec::new();
    for id in &plan.sources {
        let Some(source) = lines.get(id).and_then(|line| document.line(*line)) else {
            continue;
        };
        let made = view.lines.get(id).map_or(&[][..], Vec::as_slice);
        let baked = made.iter().map(|made| {
            let direction = direction_of.get(&*shown_style_name(&made.style));
            let line = baked_line(made, source, direction.copied().unwrap_or_default());
            (line, true)
        });
        let mut baked: Beside = baked.collect();
        if let Some(karaoke) = binding.karaoke_of(source.id) {
            let (at, plain) = karaoke_makers.plain_lines(karaoke, view);
            let plain = plain.into_iter();
            baked.splice(at..at, plain.map(|line| (in_place_of(line, source), false)));
            replaced.push(source.id);
        } else if let Some(&own) = view.before_own.get(id) {
            let above = baked.split_off(own.min(baked.len()));
            before.insert(source.id, baked);
            baked = above;
        } else {
            replaced.push(source.id);
        }
        after.insert(source.id, baked);
    }

    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let sources = plan.sources.iter();
    let changes: HashSet<HssId> = sources
        .flat_map(|source| changes_in_lines(binding, view, source))
        .collect();
    edit_hss(document, |hss| {
        remove_blocks(hss, &plan.blocks);
        let baked: Vec<HssId> = plan.sources.iter().cloned().collect();
        release_sources(hss, &baked, |_| true);
        take_changes(hss, &changes);
        Ok(())
    })?;
    let baked = plan.sources.iter().filter_map(|id| view.lines.get(id));
    add_used_styles(document, &view.styles, baked.flatten());
    for source in replaced {
        if edit_karaoke(document, source, |karaoke| karaoke.comment = true).is_ok() {
            continue;
        }
        if let Some(line) = document.line(source).filter(|line| !line.comment) {
            let mut line = Line::clone(line);
            line.comment = true;
            document.replace_line(SharedLine::new(line));
        }
    }
    Ok(place(document, before, after))
}

fn place(
    document: &mut SubtitleDocument,
    mut before: HashMap<LineId, Beside>,
    mut after: HashMap<LineId, Beside>,
) -> Baked {
    let is_part = |line: LineId| {
        let origin = HssBinding::of(document).and_then(|binding| binding.origin(line));
        matches!(
            origin.map(|origin| &origin.kind),
            Some(OriginKind::KaraokePart(_))
        )
    };
    let mut order = Vec::new();
    let mut source_of = Vec::new();
    let mut waiting: Option<(LineId, Beside)> = None;
    let mut put = |order: &mut Vec<_>, source: LineId, lines: Beside| {
        for (line, is_made) in lines {
            if is_made {
                source_of.push((order.len(), source));
            }
            order.push(Arranged::New(line));
        }
    };
    for line in document.lines() {
        if !is_part(line.id)
            && let Some((source, lines)) = waiting.take()
        {
            put(&mut order, source, lines);
        }
        if let Some(lines) = before.remove(&line.id) {
            put(&mut order, line.id, lines);
        }
        order.push(Arranged::Keep(line.id));
        if let Some(lines) = after.remove(&line.id) {
            waiting = Some((line.id, lines));
        }
    }
    if let Some((source, lines)) = waiting {
        put(&mut order, source, lines);
    }
    document.arrange_lines(order);

    let ids: Vec<LineId> = document.lines().map(|line| line.id).collect();
    let mut baked = Baked::default();
    for (at, source) in source_of {
        match baked.sources.last_mut() {
            Some((last, lines)) if *last == source => lines.push(ids[at]),
            _ => baked.sources.push((source, vec![ids[at]])),
        }
    }
    baked
}

impl GeneratedView {
    /// The Lines read back from a compiled ASS, as a finished run gives them.
    pub fn read_back(lines: GeneratedLines) -> Self {
        let sources = lines.keys().map(|id| (id.clone(), SourceState::Ready));
        Self {
            sources: Arc::new(sources.collect()),
            lines: Arc::new(lines),
            ..Self::default()
        }
    }
}

/// Turns what the blocks of `sources` made into ordinary Lines, in the place it compiles to. A karaoke block becomes a
/// comment; an effect or motion block goes, with the output of its other sources baked too.
///
/// `view` must be about `document` as it is now. On an error the Document is unchanged.
pub fn bake(
    document: &mut SubtitleDocument,
    view: &GeneratedView,
    sources: &[LineId],
) -> Result<Baked, GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let ids = ids_of(binding, sources)?;
    let planner = Planner::of(binding, document, view);
    let mut plan = Plan::default();
    for (line, id) in &ids {
        planner.add(&mut plan, *line, id)?;
    }
    apply(document, view, &plan)
}

/// As [`bake`], for every source of the file itself. What an included file has, or what isn't made yet,
/// stays generated. An error says why when that is all there is.
pub fn bake_all(
    document: &mut SubtitleDocument,
    view: &GeneratedView,
) -> Result<Baked, GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let planner = Planner::of(binding, document, view);
    let mut plan = Plan::default();
    let made = view.lines.iter().filter(|(_, lines)| !lines.is_empty());
    let made: Vec<&HssId> = made.map(|(id, _)| id).collect();
    let mut refused = None;
    for id in &made {
        if let Some(&line) = planner.shown.own.get(id)
            && let Err(why) = planner.add(&mut plan, line, id)
        {
            refused.get_or_insert(why);
        }
    }
    if plan.sources.is_empty() {
        let mut included = made.iter().filter_map(|id| planner.shown.included.get(*id));
        let included = included.next().copied();
        return Err(refused
            .or(included.map(GeneratedEditError::Included))
            .unwrap_or(GeneratedEditError::NothingToBake));
    }
    let left = made.iter().filter(|id| !plan.sources.contains(**id));
    let left = left.count();
    let baked = apply(document, view, &plan)?;
    Ok(Baked { left, ..baked })
}

/// Removes the effects of `sources`, which stay as ordinary Lines, and takes them out of their motion blocks, whose
/// other Lines keep moving. The changes of their generated Lines go too, see [`HssBinding::left_out`]. Gives how many
/// blocks changed.
pub fn remove_effects(
    document: &mut SubtitleDocument,
    sources: &[LineId],
) -> Result<usize, GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let ids = ids_of(binding, sources)?;
    let generators = generators(&binding.hss);
    let mut blocks = HashSet::new();
    for (line, id) in &ids {
        let at = generators.get(id);
        blocks.insert(*at.ok_or(GeneratedEditError::NothingGenerated(*line))?);
    }
    let count = blocks.len();
    blocks.retain(|at| matches!(binding.hss.blocks[*at], HssBlock::Effect(_)));
    let is_motion = |block: &HssBlock| matches!(block, HssBlock::Motion(_));
    let moves = |id: &HssId| is_motion(&binding.hss.blocks[generators[id]]);
    let still: Vec<HssId> = ids.iter().map(|(_, id)| id.clone()).filter(moves).collect();
    let id_at = |at: usize| binding.hss.blocks[at].id();
    let removed: HashSet<&HssId> = blocks.iter().filter_map(|at| id_at(*at)).collect();
    let is_of_removed = |change: &&ChangeBlock| {
        let maker = generators.get(&change.source).and_then(|at| id_at(*at));
        removed.contains(&change.by)
            || (still.contains(&change.source) && maker == Some(&change.by))
    };
    let changes = binding.changes().filter(is_of_removed);
    let changes: HashSet<HssId> = changes.map(|change| change.id.clone()).collect();
    edit_hss(document, |hss| {
        remove_blocks(hss, &blocks);
        release_sources(hss, &still, is_motion);
        take_changes(hss, &changes);
        Ok(())
    })?;
    note_left_out(document, changes.len());
    Ok(count)
}

fn seed_of(block: &mut HssBlock) -> Option<&mut Option<HssId>> {
    match block {
        HssBlock::Template(template) => Some(&mut template.seed),
        HssBlock::Graph(graph) => Some(&mut graph.seed),
        HssBlock::Effect(effect) => Some(&mut effect.seed),
        _ => None,
    }
}

impl HssBinding {
    pub(crate) fn directions(&self) -> HashMap<String, TextDirection> {
        let included = self.included.iter().flat_map(|included| &included.styles);
        let own = self.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Style(style) => Some(style),
            _ => None,
        });
        let styles = included.chain(own);
        let styles = styles.map(|style| (shown_style_name(&style.name), style.direction));
        let chosen = self.directions.iter();
        let chosen = chosen.map(|(name, direction)| (name.clone(), *direction));
        styles.chain(chosen).collect()
    }

    /// The template, graph, effect and motion blocks of the file itself that make Lines from `source`.
    pub fn line_makers<'a>(&'a self, document: &'a SubtitleDocument) -> LineMakers<'a> {
        let shared = self.hss.blocks.iter().enumerate();
        let shared = shared.filter_map(|(at, block)| match block {
            HssBlock::Template(template) => Some((at, SharedMaker::Template(template))),
            HssBlock::Graph(graph) => Some((at, SharedMaker::Graph(graph.scope()))),
            _ => None,
        });
        LineMakers {
            binding: self,
            document,
            by_source: generators(&self.hss),
            shared: shared.collect(),
        }
    }

    /// The karaoke block `line` shows, as it is now, in the file itself or an included one.
    fn karaoke_of(&self, line: LineId) -> Option<&KaraokeBlock> {
        let origin = self.origin(line)?;
        if !matches!(origin.kind, OriginKind::Included { .. }) {
            return self.karaoke_block(line);
        }
        let mut blocks = self.included.iter().flat_map(|included| &included.blocks);
        match blocks.find(|(block, _)| block.id() == Some(&origin.id)) {
            Some((HssBlock::Karaoke(karaoke), _)) => Some(karaoke),
            _ => None,
        }
    }
}

enum SharedMaker<'a> {
    Template(&'a TemplateBlock),
    Graph(GraphScope),
}

/// The file's own blocks that make Lines, to look up by source.
pub struct LineMakers<'a> {
    binding: &'a HssBinding,
    document: &'a SubtitleDocument,
    by_source: HashMap<&'a HssId, usize>,
    shared: Vec<(usize, SharedMaker<'a>)>,
}

impl<'a> LineMakers<'a> {
    pub fn of(&self, source: LineId) -> Vec<&'a HssBlock> {
        let places = self.places_of(source).into_iter();
        places.map(|at| &self.binding.hss.blocks[at]).collect()
    }

    /// As [`of`](Self::of), with every template of the file when one runs on `source`: templates run together.
    pub fn run_for(&self, source: LineId) -> Vec<&'a HssBlock> {
        let places = self.run_places_of(source).into_iter();
        places.map(|at| &self.binding.hss.blocks[at]).collect()
    }

    fn run_places_of(&self, source: LineId) -> Vec<usize> {
        let blocks = &self.binding.hss.blocks;
        let is_template = |at: &usize| matches!(blocks[*at], HssBlock::Template(_));
        let mut places = self.places_of(source);
        places.retain(|at| !is_template(at));
        if self.runs_templates(source) {
            let templates = blocks
                .iter()
                .enumerate()
                .filter_map(|(at, block)| match block {
                    HssBlock::Template(_) => Some(at),
                    _ => None,
                });
            places.extend(templates);
        }
        places
    }

    fn runs_templates(&self, source: LineId) -> bool {
        let sung = |line| self.binding.karaoke_of(line).filter(|it| !it.comment);
        let Some(karaoke) = sung(source) else {
            return false;
        };
        let is_first = || {
            let first = self.document.lines().find_map(|line| sung(line.id));
            first.is_some_and(|first| first.id == karaoke.id)
        };
        self.shared.iter().any(|(_, maker)| match maker {
            SharedMaker::Template(template) => {
                karaoke.shown_styles().any(|style| template.replaces(style))
                    || (template.class == TemplateClass::Once && is_first())
            }
            SharedMaker::Graph(_) => false,
        })
    }

    fn places_of(&self, source: LineId) -> Vec<usize> {
        let Some(id) = self.binding.hss_id(source) else {
            return Vec::new();
        };
        let own = self.by_source.get(&id).copied();
        let line = self.document.line(source);
        let line = line.filter(|line| !line.comment && own.is_none());
        let karaoke = self.binding.karaoke_of(source);
        let shared = self
            .shared
            .iter()
            .filter(|(_, maker)| match (karaoke, maker) {
                (Some(karaoke), _) if karaoke.comment => false,
                (Some(karaoke), SharedMaker::Template(template)) => {
                    karaoke.shown_styles().any(|style| template.selects(style))
                }
                (Some(karaoke), SharedMaker::Graph(graph)) => {
                    graph.takes_karaoke(&id, karaoke.shown_styles())
                }
                (None, SharedMaker::Graph(graph)) => line.is_some_and(|line| {
                    let style = String::from_utf8_lossy(&line.style);
                    graph.takes_line(&id, &style, &String::from_utf8_lossy(&line.effect))
                }),
                (None, SharedMaker::Template(_)) => false,
            });
        own.into_iter().chain(shared.map(|(at, _)| *at)).collect()
    }
}

/// Gives the blocks that make Lines from `sources` a new `seed:`. A block's other sources change with it.
pub fn reroll(
    document: &mut SubtitleDocument,
    sources: &[LineId],
) -> Result<(), GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    let makers = binding.line_makers(document);
    let mut places = HashSet::new();
    for &source in sources {
        let found = makers.run_places_of(source);
        let mut seeded = found
            .into_iter()
            .filter(|at| !matches!(binding.hss.blocks[*at], HssBlock::Motion(_)))
            .peekable();
        if seeded.peek().is_none() {
            return Err(GeneratedEditError::NothingGenerated(source));
        }
        places.extend(seeded);
    }
    let seed = HssId::generate()?;
    edit_hss(document, |hss| {
        for at in places {
            if let Some(own) = seed_of(&mut hss.blocks[at]) {
                *own = Some(seed.clone());
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Gives the file, and each block that has its own, a new `seed:`.
pub fn reroll_all(document: &mut SubtitleDocument) -> Result<(), GeneratedEditError> {
    let seed = HssId::generate()?;
    edit_hss(document, |hss| {
        for block in &mut hss.blocks {
            if let Some(own) = seed_of(block)
                && own.is_some()
            {
                *own = Some(seed.clone());
            }
        }
        hss.header.seed = Some(seed);
        Ok(())
    })?;
    Ok(())
}

/// Raises the file's `engine:` to this version's rules. False when it already has them.
pub fn update_rules(document: &mut SubtitleDocument) -> Result<bool, GeneratedEditError> {
    let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
    if binding.hss.header.engine >= CURRENT_ENGINE {
        return Ok(false);
    }
    edit_hss(document, |hss| {
        hss.header.engine = CURRENT_ENGINE;
        Ok(())
    })?;
    Ok(true)
}
