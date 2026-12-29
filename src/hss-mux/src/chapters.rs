use hikari_hss::{
    BlockMeta, ChapterBlock, ChapterParent as Parent, EditionBlock, HssBlock, HssDocument,
    HssHeader, HssId, IdError, PlacedBlock as Placed, arrange_blocks as arrange, encode_hss,
    parse_hss, resolve_chapter_parents as parents,
};
use hikari_matroska::mux::chapters::{ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet};
use hikari_subtitle::DocumentTime;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const NS_PER_MS: u64 = 1_000_000;
const UNDETERMINED: &str = "und";

/// Why [`set_chapters`] changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChaptersRefusal {
    ReadOnly,
    /// The file can't hold this edition as it is, for example with two names in one language.
    EditionNotKept {
        name: Option<String>,
    },
    /// The file can't hold this chapter as it is, for example with two names in one language.
    ChapterNotKept {
        name: Option<String>,
        start_ns: u64,
    },
    IdGeneration(IdError),
}

impl From<IdError> for ChaptersRefusal {
    fn from(error: IdError) -> Self {
        Self::IdGeneration(error)
    }
}

fn uid(kind: &str, id: &HssId) -> u64 {
    let digest = Sha256::digest(format!("{kind} {id}"));
    let bytes: [u8; 8] = std::array::from_fn(|i| digest[i]);
    u64::from_be_bytes(bytes).max(1)
}

fn edition_uid(id: &HssId) -> u64 {
    uid("edition", id)
}

fn chapter_uid(id: &HssId) -> u64 {
    uid("chapter", id)
}

fn default_language(header: &HssHeader) -> &str {
    header
        .language
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or(UNDETERMINED)
}

fn to_ns(time: DocumentTime) -> u64 {
    u64::try_from(time.microseconds())
        .unwrap_or(0)
        .saturating_mul(1_000)
}

fn round_to_ms(ns: u64) -> u64 {
    (ns.saturating_add(NS_PER_MS / 2) / NS_PER_MS).saturating_mul(NS_PER_MS)
}

fn to_time(ns: u64) -> DocumentTime {
    DocumentTime::from_microseconds(i64::try_from(round_to_ms(ns) / 1_000).unwrap_or(i64::MAX))
}

fn displays(
    name: Option<&String>,
    localized: &[(String, String)],
    language: &str,
) -> Vec<ChapterDisplay> {
    name.map(|title| (language, title))
        .into_iter()
        .chain(localized.iter().map(|(l, title)| (l.as_str(), title)))
        .map(|(language, title)| ChapterDisplay {
            title: title.clone(),
            language_bcp47: language.to_owned(),
            language_legacy: None,
        })
        .collect()
}

struct Blocks<'a> {
    editions: Vec<&'a EditionBlock>,
    chapters: Vec<(usize, &'a ChapterBlock)>,
}

impl<'a> Blocks<'a> {
    fn of(document: &'a HssDocument) -> Self {
        let mut blocks = Self {
            editions: Vec::new(),
            chapters: Vec::new(),
        };
        for (i, block) in document.blocks.iter().enumerate() {
            match block {
                HssBlock::Edition(edition) => blocks.editions.push(edition),
                HssBlock::Chapter(chapter) => blocks.chapters.push((i, chapter)),
                _ => {}
            }
        }
        blocks
    }
}

/// The file's own editions and chapters. Each `uid` comes from the block's id, so it stays the same until the block is removed.
///
/// Chapters without an `[edition]` block are in one default edition with no `uid`.
pub fn chapters_of(document: &HssDocument) -> ChapterSet {
    let language = default_language(&document.header);
    let blocks = Blocks::of(document);
    let default = blocks.editions.iter().position(|e| e.default).unwrap_or(0);
    let mut editions: Vec<ChapterEdition> = blocks
        .editions
        .iter()
        .enumerate()
        .map(|(i, edition)| ChapterEdition {
            uid: Some(edition_uid(&edition.id)),
            default: i == default,
            hidden: edition.hidden,
            ordered: edition.ordered,
            displays: displays(edition.name.as_ref(), &edition.localized_names, language),
            atoms: Vec::new(),
        })
        .collect();
    if editions.is_empty() && !blocks.chapters.is_empty() {
        editions.push(ChapterEdition {
            default: true,
            ..ChapterEdition::default()
        });
    }

    let chapters: Vec<&ChapterBlock> = blocks.chapters.iter().map(|(_, c)| *c).collect();
    let ids: Vec<&HssId> = blocks.editions.iter().map(|e| &e.id).collect();
    let mut nested: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut top: Vec<(usize, usize)> = Vec::new();
    for (chapter, parent) in parents(&chapters, &ids, default).into_iter().enumerate() {
        match parent {
            Parent::Edition(edition) => top.push((edition, chapter)),
            Parent::Chapter(parent) => nested.entry(parent).or_default().push(chapter),
        }
    }
    for (edition, chapter) in top {
        editions[edition]
            .atoms
            .push(atom(chapter, &chapters, &nested, language));
    }
    ChapterSet { editions }
}

fn atom(
    at: usize,
    chapters: &[&ChapterBlock],
    nested: &HashMap<usize, Vec<usize>>,
    language: &str,
) -> ChapterAtom {
    let chapter = chapters[at];
    ChapterAtom {
        uid: Some(chapter_uid(&chapter.id)),
        start_ns: to_ns(chapter.start),
        end_ns: chapter.end.map(to_ns),
        hidden: chapter.hidden,
        enabled: !chapter.disabled,
        displays: displays(chapter.name.as_ref(), &chapter.localized_names, language),
        children: nested.get(&at).map_or_else(Vec::new, |children| {
            children
                .iter()
                .map(|&child| atom(child, chapters, nested, language))
                .collect()
        }),
    }
}

fn held_displays(displays: &[ChapterDisplay], language: &str) -> Vec<ChapterDisplay> {
    let mut held: Vec<ChapterDisplay> = displays
        .iter()
        .map(|display| ChapterDisplay {
            title: display.title.clone(),
            language_bcp47: if display.language_bcp47.is_empty() {
                UNDETERMINED.to_owned()
            } else {
                display.language_bcp47.clone()
            },
            language_legacy: None,
        })
        .collect();
    if let Some(at) = held.iter().position(|d| d.language_bcp47 == language) {
        held[..=at].rotate_right(1);
    }
    held
}

fn held_atom(atom: &ChapterAtom, language: &str) -> ChapterAtom {
    ChapterAtom {
        start_ns: round_to_ms(atom.start_ns),
        end_ns: atom.end_ns.map(round_to_ms),
        displays: held_displays(&atom.displays, language),
        children: held_atoms(&atom.children, language),
        ..*atom
    }
}

fn held_atoms(atoms: &[ChapterAtom], language: &str) -> Vec<ChapterAtom> {
    atoms.iter().map(|atom| held_atom(atom, language)).collect()
}

/// Whether an edition needs no `[edition]` block when it is the only one.
fn is_plain(edition: &ChapterEdition) -> bool {
    edition.uid.is_none() && !edition.hidden && !edition.ordered && edition.displays.is_empty()
}

/// `chapters` as the file holds them: whole milliseconds, one default edition, and the file's own language first.
fn held(chapters: &ChapterSet, language: &str) -> ChapterSet {
    if chapters.is_empty() && chapters.editions.iter().all(is_plain) {
        return ChapterSet::default();
    }
    let default = chapters.editions.iter().position(|e| e.default);
    ChapterSet {
        editions: chapters
            .editions
            .iter()
            .enumerate()
            .map(|(i, edition)| ChapterEdition {
                default: i == default.unwrap_or(0),
                displays: held_displays(&edition.displays, language),
                atoms: held_atoms(&edition.atoms, language),
                ..*edition
            })
            .collect(),
    }
}

fn names(displays: &[ChapterDisplay], language: &str) -> (Option<String>, Vec<(String, String)>) {
    let own = displays
        .first()
        .filter(|d| d.language_bcp47 == language)
        .map(|d| d.title.clone());
    let localized = displays
        .iter()
        .skip(usize::from(own.is_some()))
        .map(|d| (d.language_bcp47.clone(), d.title.clone()))
        .collect();
    (own, localized)
}

struct Item {
    kept: Option<usize>,
    siblings: usize,
    subtree_end: usize,
    block: ChapterBlock,
}

struct Edits<'a> {
    language: &'a str,
    used: HashSet<HssId>,
    linkable: HashSet<&'a HssId>,
    kept: HashMap<u64, (usize, &'a ChapterBlock)>,
    shown: HashMap<u64, &'a ChapterAtom>,
    items: Vec<Item>,
    siblings: Vec<Vec<usize>>,
}

struct Target {
    id: Option<HssId>,
    is_default: bool,
}

fn index_atoms<'a>(atoms: &'a [ChapterAtom], out: &mut HashMap<u64, &'a ChapterAtom>) {
    for atom in atoms {
        out.extend(atom.uid.map(|uid| (uid, atom)));
        index_atoms(&atom.children, out);
    }
}

impl Edits<'_> {
    fn new_id(&mut self) -> Result<HssId, IdError> {
        loop {
            let id = HssId::generate()?;
            if self.used.insert(id.clone()) {
                return Ok(id);
            }
        }
    }

    fn chapter(
        &mut self,
        atom: &ChapterAtom,
        target: &Target,
    ) -> Result<(Option<usize>, ChapterBlock), IdError> {
        let (name, localized_names) = names(&atom.displays, self.language);
        let start = to_time(atom.start_ns);
        let end = atom.end_ns.map(to_time);
        let known = atom
            .uid
            .and_then(|uid| Some((self.kept.remove(&uid)?, *self.shown.get(&uid)?)));
        let Some(((at, block), shown)) = known else {
            return Ok((
                None,
                ChapterBlock {
                    id: self.new_id()?,
                    start,
                    name,
                    localized_names,
                    end,
                    parent: target.id.clone().filter(|_| !target.is_default),
                    hidden: atom.hidden,
                    disabled: !atom.enabled,
                    meta: BlockMeta::edited_default(),
                },
            ));
        };

        let mut block = block.clone();
        let mut edited = false;
        if shown.start_ns != atom.start_ns {
            block.start = start;
            edited = true;
        }
        if shown.end_ns != atom.end_ns {
            block.end = end;
            edited = true;
        }
        if shown.displays != atom.displays {
            (block.name, block.localized_names) = (name, localized_names);
            edited = true;
        }
        if (shown.hidden, shown.enabled) != (atom.hidden, atom.enabled) {
            (block.hidden, block.disabled) = (atom.hidden, !atom.enabled);
            edited = true;
        }
        let in_place = match &block.parent {
            None => target.is_default,
            Some(parent) => {
                target.id.as_ref() == Some(parent)
                    || (target.is_default && !self.linkable.contains(parent))
            }
        };
        if !in_place {
            block.parent = target.id.clone().filter(|_| !target.is_default);
            edited = true;
        }
        block.meta.edited |= edited;
        Ok((Some(at), block))
    }

    fn add(&mut self, atoms: &[ChapterAtom], target: &Target) -> Result<(), IdError> {
        let siblings = self.siblings.len();
        self.siblings.push(Vec::new());
        for atom in atoms {
            let (kept, block) = self.chapter(atom, target)?;
            let nested = Target {
                id: Some(block.id.clone()),
                is_default: false,
            };
            let at = self.items.len();
            self.siblings[siblings].push(at);
            self.items.push(Item {
                kept,
                siblings,
                subtree_end: at,
                block,
            });
            self.add(&atom.children, &nested)?;
            self.items[at].subtree_end = self.items.len();
        }
        Ok(())
    }

    /// The chapters in file order: kept ones stay in place if each parent's order allows it, new ones follow the chapter before them.
    fn into_blocks(self) -> Vec<Placed> {
        let Self {
            items, siblings, ..
        } = self;
        let mut order: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].kept.is_some())
            .collect();
        let in_order = siblings
            .iter()
            .all(|group| group.iter().filter_map(|&i| items[i].kept).is_sorted());
        if in_order {
            order.sort_by_key(|&i| items[i].kept);
        }
        for (i, item) in items.iter().enumerate() {
            if item.kept.is_some() {
                continue;
            }
            let place = |wanted: usize| order.iter().position(|&placed| placed == wanted);
            let group = &siblings[item.siblings];
            let nth = group.partition_point(|&sibling| sibling < i);
            let placed = |next: &&usize| items[**next].kept.is_some();
            let before_next = group[nth + 1..]
                .iter()
                .filter(placed)
                .find_map(|&next| place(next));
            let after_previous = nth.checked_sub(1).and_then(|previous| {
                let previous = group[previous];
                order
                    .iter()
                    .rposition(|placed| (previous..items[previous].subtree_end).contains(placed))
                    .map(|at| at + 1)
            });
            let after_parent = || {
                (0..i)
                    .rfind(|&p| items[p].subtree_end > i)
                    .and_then(place)
                    .map(|at| at + 1)
            };
            let at = match (after_previous, before_next) {
                (Some(after), Some(before)) => after.min(before),
                (Some(at), None) | (None, Some(at)) => at,
                (None, None) => after_parent().unwrap_or(order.len()),
            };
            order.insert(at, i);
        }

        let mut items: Vec<Option<Item>> = items.into_iter().map(Some).collect();
        order
            .into_iter()
            .filter_map(|i| items[i].take())
            .map(|item| {
                let block = HssBlock::Chapter(item.block);
                match item.kept {
                    Some(_) => Placed::Kept(block),
                    None => Placed::New(block),
                }
            })
            .collect()
    }
}

/// Writes `chapters` into the file's `[edition]` and `[chapter]` blocks, and lays out again only the blocks that changed.
///
/// Editions and chapters are matched by the `uid` that [`chapters_of`] gave them. Any other `uid`, or none, makes a new block
/// with a new id, so read the chapters again after a change. The order is kept as given; sort by start time before.
/// On an error the document is unchanged.
pub fn set_chapters(
    document: &mut HssDocument,
    chapters: &ChapterSet,
) -> Result<(), ChaptersRefusal> {
    if document.is_read_only() {
        return Err(ChaptersRefusal::ReadOnly);
    }
    let language = default_language(&document.header).to_owned();
    let wanted = held(chapters, &language);
    let shown = held(&chapters_of(document), &language);
    if wanted == shown {
        return Ok(());
    }

    let blocks = Blocks::of(document);
    let mut edits = Edits {
        language: &language,
        used: document
            .blocks
            .iter()
            .filter_map(HssBlock::id)
            .chain(&document.header.seed)
            .cloned()
            .collect(),
        linkable: blocks
            .editions
            .iter()
            .map(|e| &e.id)
            .chain(blocks.chapters.iter().map(|(_, c)| &c.id))
            .collect(),
        kept: blocks
            .chapters
            .iter()
            .map(|(at, chapter)| (chapter_uid(&chapter.id), (*at, *chapter)))
            .collect(),
        shown: HashMap::new(),
        items: Vec::new(),
        siblings: Vec::new(),
    };
    for edition in &shown.editions {
        index_atoms(&edition.atoms, &mut edits.shown);
    }

    let editions = edition_blocks(&wanted, &shown, &blocks, &mut edits)?;
    for (i, edition) in wanted.editions.iter().enumerate() {
        let target = Target {
            id: editions.get(i).and_then(|e| e.block().id().cloned()),
            is_default: edition.default,
        };
        edits.add(&edition.atoms, &target)?;
    }
    let chapters = edits.into_blocks();

    check(document, &editions, &chapters, &wanted)?;
    let is_edition = |b: &HssBlock| matches!(b, HssBlock::Edition(_));
    let is_chapter = |b: &HssBlock| matches!(b, HssBlock::Chapter(_));
    let blocks = std::mem::take(&mut document.blocks);
    let blocks = arrange(blocks, chapters, is_chapter, 6);
    document.blocks = arrange(blocks, editions, is_edition, 5);
    Ok(())
}

fn edition_blocks(
    wanted: &ChapterSet,
    shown: &ChapterSet,
    blocks: &Blocks<'_>,
    edits: &mut Edits<'_>,
) -> Result<Vec<Placed>, IdError> {
    if let [only] = &wanted.editions[..]
        && is_plain(only)
    {
        return Ok(Vec::new());
    }
    let mut kept: HashMap<u64, (&EditionBlock, &ChapterEdition)> = blocks
        .editions
        .iter()
        .zip(&shown.editions)
        .map(|(block, shown)| (edition_uid(&block.id), (*block, shown)))
        .collect();
    let mut out = Vec::with_capacity(wanted.editions.len());
    for edition in &wanted.editions {
        let (name, localized_names) = names(&edition.displays, edits.language);
        let known = edition.uid.and_then(|uid| kept.remove(&uid));
        let Some((block, shown)) = known else {
            out.push((
                true,
                EditionBlock {
                    id: edits.new_id()?,
                    name,
                    localized_names,
                    default: false,
                    hidden: edition.hidden,
                    ordered: edition.ordered,
                    meta: BlockMeta::edited_default(),
                },
            ));
            continue;
        };
        let mut block = block.clone();
        if shown.displays != edition.displays {
            (block.name, block.localized_names) = (name, localized_names);
            block.meta.edited = true;
        }
        if (shown.hidden, shown.ordered) != (edition.hidden, edition.ordered) {
            (block.hidden, block.ordered) = (edition.hidden, edition.ordered);
            block.meta.edited = true;
        }
        out.push((false, block));
    }

    let default = wanted.editions.iter().position(|e| e.default);
    let written = out.iter().position(|(_, block)| block.default);
    if default != Some(written.unwrap_or(0)) {
        for (i, (_, block)) in out.iter_mut().enumerate() {
            let is_default = default == Some(i);
            block.meta.edited |= block.default != is_default;
            block.default = is_default;
        }
    }
    let placed = out.into_iter().map(|(is_new, block)| {
        let block = HssBlock::Edition(block);
        if is_new {
            Placed::New(block)
        } else {
            Placed::Kept(block)
        }
    });
    Ok(placed.collect())
}

/// Reads the new blocks back and names the first edition or chapter that isn't as `wanted`.
fn check(
    document: &HssDocument,
    editions: &[Placed],
    chapters: &[Placed],
    wanted: &ChapterSet,
) -> Result<(), ChaptersRefusal> {
    let mut header = HssHeader::with_defaults();
    header.language.clone_from(&document.header.language);
    header.meta.edited = true;
    let written = encode_hss(&HssDocument {
        source: document.source.clone(),
        encoding: document.encoding,
        version: document.version,
        read_only: Vec::new(),
        header,
        blocks: editions
            .iter()
            .chain(chapters)
            .map(|placed| placed.block().clone())
            .collect(),
    });
    let read = parse_hss(&written).document;
    let read = held(&chapters_of(&read), default_language(&document.header));
    let first_name = |displays: &[ChapterDisplay]| displays.first().map(|d| d.title.clone());
    for (i, edition) in wanted.editions.iter().enumerate() {
        let read = read.editions.get(i);
        let same = read.is_some_and(|read| {
            (read.default, read.hidden, read.ordered, &read.displays)
                == (
                    edition.default,
                    edition.hidden,
                    edition.ordered,
                    &edition.displays,
                )
        });
        if !same {
            return Err(ChaptersRefusal::EditionNotKept {
                name: first_name(&edition.displays),
            });
        }
        if let Some(lost) = first_lost(&edition.atoms, read.map_or(&[], |r| &r.atoms)) {
            return Err(ChaptersRefusal::ChapterNotKept {
                name: first_name(&lost.displays),
                start_ns: lost.start_ns,
            });
        }
    }
    Ok(())
}

fn first_lost<'a>(wanted: &'a [ChapterAtom], read: &[ChapterAtom]) -> Option<&'a ChapterAtom> {
    wanted.iter().enumerate().find_map(|(i, atom)| {
        let same = |read: &&ChapterAtom| {
            (
                read.start_ns,
                read.end_ns,
                read.hidden,
                read.enabled,
                &read.displays,
            ) == (
                atom.start_ns,
                atom.end_ns,
                atom.hidden,
                atom.enabled,
                &atom.displays,
            )
        };
        match read.get(i).filter(same) {
            Some(read) => first_lost(&atom.children, &read.children),
            None => Some(atom),
        }
    })
}
