use std::collections::{BTreeSet, HashSet};
use std::mem;

use hikari_hss::{
    BlockMeta, ExtraItem, HssBlock, HssDocument, HssHeader, MuxBlock, MuxChaptersSource,
    MuxTrackBlock, ResolvedDocument, encode_block, encode_hss, parse_hss,
};
use hikari_matroska::mux::ChapterSourceChoice;
use hikari_matroska::mux::picks::{MuxPicks, TrackPicks};
use hikari_subtitle::DocumentTime;

/// Why [`set_picks`] changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PicksRefusal {
    ReadOnly,
    /// The file would not give the choices back as they are.
    NotKept,
}

/// The choices in the file's own `[mux]` and `[mux-track]` blocks.
pub fn picks_of(document: &HssDocument) -> MuxPicks {
    let mux = document.blocks.iter().find_map(|block| match block {
        HssBlock::Mux(mux) => Some(mux),
        _ => None,
    });
    picks_in(mux, tracks_of(document))
}

/// The choices of a file with the ones of the series files it includes.
pub fn picks_with_includes(document: &ResolvedDocument) -> MuxPicks {
    picks_in(document.mux.as_ref(), document.mux_tracks.iter())
}

fn tracks_of(document: &HssDocument) -> impl Iterator<Item = &MuxTrackBlock> {
    document.blocks.iter().filter_map(|block| match block {
        HssBlock::MuxTrack(track) => Some(track),
        _ => None,
    })
}

fn picks_in<'a>(
    mux: Option<&MuxBlock>,
    tracks: impl Iterator<Item = &'a MuxTrackBlock>,
) -> MuxPicks {
    let of_file = mux.map(|mux| MuxPicks {
        source: mux.source.clone(),
        output: mux.output.clone(),
        title: mux.title.clone(),
        chapters: mux.chapters.map(|chapters| match chapters {
            MuxChaptersSource::Hss => ChapterSourceChoice::Hss,
            MuxChaptersSource::Video => ChapterSourceChoice::Video,
            MuxChaptersSource::None => ChapterSourceChoice::None,
        }),
        legacy_font_types: mux.legacy_font_types,
        subset_fonts: mux.subset_fonts,
        global_tags: mux.global_tags.clone(),
        segment_info: mux.segment_info.clone(),
        split: mux.split.clone(),
        options: mux.options.clone(),
        track: Vec::new(),
    });
    MuxPicks {
        track: tracks.map(track_picks).collect(),
        ..of_file.unwrap_or_default()
    }
}

fn track_picks(track: &MuxTrackBlock) -> TrackPicks {
    let properties = track.extra_properties.iter().filter_map(|item| match item {
        ExtraItem::Field { key, value, .. } => {
            Some((key.clone(), value.clone().unwrap_or_default()))
        }
        ExtraItem::Flag { .. } => None,
    });
    TrackPicks {
        key: track.key.clone(),
        drop: track.drop,
        name: track.name.clone(),
        language: track.language.clone(),
        default: track.default,
        forced: track.forced,
        enabled: track.enabled,
        hearing_impaired: track.hearing_impaired,
        visual_impaired: track.visual_impaired,
        text_descriptions: track.text_descriptions,
        original: track.original,
        commentary: track.commentary,
        delay_ms: track.delay.map(|delay| delay.microseconds() / 1000),
        stretch: track.stretch.clone(),
        default_duration: track.default_duration.clone(),
        timestamps: track.timestamps.clone(),
        character_set: track.character_set.clone(),
        cues: track.cues.clone(),
        compression: track.compression.clone(),
        tags: track.tags.clone(),
        options: track.options.clone(),
        properties: properties.collect(),
    }
}

/// Makes `picks` the file's own choices. No block goes away: a track block that `picks` doesn't name
/// stays as it is, and the ones that change keep their comments and unknown fields.
///
/// On an error the document is unchanged.
pub fn set_picks(document: &mut HssDocument, picks: &MuxPicks) -> Result<(), PicksRefusal> {
    if document.is_read_only() {
        return Err(PicksRefusal::ReadOnly);
    }
    if picks_of(document) == *picks {
        return Ok(());
    }
    let mut blocks = document.blocks.clone();
    let not_named = put_tracks(&mut blocks, &picks.track);
    put_mux(&mut blocks, picks);
    let mut kept = picks.clone();
    kept.track.extend(not_named);
    if !is_kept(document, &blocks, &kept) {
        return Err(PicksRefusal::NotKept);
    }
    document.blocks = blocks;
    Ok(())
}

const MUX_ORDER: u8 = 11;

fn is_mux(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Mux(_))
}

fn is_mux_track(block: &HssBlock) -> bool {
    matches!(block, HssBlock::MuxTrack(_))
}

/// Puts the changed blocks in the places of the ones that were there, in the picks' order, and a
/// new block behind the one it follows. Returns the picks of the blocks that no pick names.
fn put_tracks(blocks: &mut Vec<HssBlock>, picks: &[TrackPicks]) -> Vec<TrackPicks> {
    let mut places: Vec<usize> = Vec::new();
    let mut own: Vec<Option<MuxTrackBlock>> = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        if let HssBlock::MuxTrack(track) = block {
            places.push(at);
            own.push(Some(track.clone()));
        }
    }
    let of_picks: Vec<Option<usize>> = picks
        .iter()
        .map(|picks| {
            let is_it =
                |own: &Option<MuxTrackBlock>| own.as_ref().is_some_and(|own| own.key == picks.key);
            let at = own.iter().position(is_it)?;
            own[at].take().map(|_| at)
        })
        .collect();
    let named = of_picks.iter().flatten().map(|at| places[*at]);
    let named: BTreeSet<usize> = named.collect();
    let before = blocks.clone();
    let first = named.first().or(places.first()).copied();
    let mut next = first.unwrap_or_else(|| after_the_others(blocks));
    let mut named = named.into_iter();
    let mut added = 0;
    for (picks, at) in picks.iter().zip(of_picks) {
        let own = at.and_then(|at| match &before[places[at]] {
            HssBlock::MuxTrack(track) => Some(track),
            _ => None,
        });
        let block = HssBlock::MuxTrack(track_block(own, picks));
        match own.and_then(|_| named.next()) {
            Some(place) => {
                blocks[place + added] = block;
                next = place + added + 1;
            }
            None => {
                blocks.insert(next, block);
                next += 1;
                added += 1;
            }
        }
    }
    own.iter().flatten().map(track_picks).collect()
}

fn after_the_others(blocks: &[HssBlock]) -> usize {
    let goes_before = |block: &HssBlock| block.canonical_order() <= MUX_ORDER;
    blocks.iter().rposition(goes_before).map_or(0, |at| at + 1)
}

fn put_mux(blocks: &mut Vec<HssBlock>, picks: &MuxPicks) {
    let own = blocks.iter_mut().find_map(|block| match block {
        HssBlock::Mux(mux) => Some(mux),
        _ => None,
    });
    let wanted = MuxPicks {
        track: Vec::new(),
        ..picks.clone()
    };
    match own {
        Some(own) if picks_in(Some(&*own), std::iter::empty()) == wanted => {}
        Some(own) => set_mux(own, picks),
        None if wanted == MuxPicks::default() => {}
        None => {
            let mut mux = MuxBlock {
                meta: BlockMeta::edited_default(),
                ..MuxBlock::default()
            };
            set_mux(&mut mux, picks);
            let first = blocks.iter().position(is_mux_track);
            let at = first.unwrap_or_else(|| after_the_others(blocks));
            blocks.insert(at, HssBlock::Mux(mux));
        }
    }
}

fn set_mux(mux: &mut MuxBlock, picks: &MuxPicks) {
    mux.source.clone_from(&picks.source);
    mux.output.clone_from(&picks.output);
    mux.title.clone_from(&picks.title);
    mux.chapters = picks.chapters.map(|chapters| match chapters {
        ChapterSourceChoice::Hss => MuxChaptersSource::Hss,
        ChapterSourceChoice::Video => MuxChaptersSource::Video,
        ChapterSourceChoice::None => MuxChaptersSource::None,
    });
    mux.legacy_font_types = picks.legacy_font_types;
    mux.subset_fonts = picks.subset_fonts;
    mux.global_tags.clone_from(&picks.global_tags);
    mux.segment_info.clone_from(&picks.segment_info);
    mux.split.clone_from(&picks.split);
    mux.options.clone_from(&picks.options);
    mux.meta.edited = true;
    let written = encode_block(&HssBlock::Mux(mux.clone()));
    keep_comments_of_removed_fields(&mut mux.meta, &written);
}

/// Moves the comments above fields that `written`, the block as text, doesn't have to its end.
fn keep_comments_of_removed_fields(meta: &mut BlockMeta, written: &[u8]) {
    let written = String::from_utf8_lossy(written);
    let is_written = |key: &str| {
        written.lines().any(|line| {
            let rest = line.strip_prefix(key);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
        })
    };
    let (kept, removed): (Vec<_>, Vec<_>) = mem::take(&mut meta.field_comments)
        .into_iter()
        .partition(|(key, _)| is_written(key));
    meta.field_comments = kept;
    let removed = removed.into_iter().flat_map(|(_, comments)| comments);
    meta.trailing_comments.splice(..0, removed);
}

fn track_block(own: Option<&MuxTrackBlock>, picks: &TrackPicks) -> MuxTrackBlock {
    if let Some(own) = own.filter(|own| track_picks(own) == *picks) {
        return own.clone();
    }
    let (extra_properties, mut meta) = own
        .map(|own| (own.extra_properties.clone(), own.meta.clone()))
        .unwrap_or_default();
    let names: HashSet<&String> = picks.properties.keys().collect();
    let (mut extra_properties, removed): (Vec<_>, Vec<_>) =
        extra_properties.into_iter().partition(|item| match item {
            ExtraItem::Field { key, .. } => names.contains(key),
            ExtraItem::Flag { .. } => true,
        });
    for item in removed {
        if let ExtraItem::Field { comments, .. } = item {
            meta.trailing_comments.extend(comments);
        }
    }
    for (name, picked) in &picks.properties {
        let same = |item: &&mut ExtraItem| item.key() == name;
        match extra_properties.iter_mut().find(same) {
            Some(ExtraItem::Field { value, .. })
                if value.as_deref().unwrap_or_default() == picked => {}
            Some(ExtraItem::Field { value, .. }) => *value = Some(picked.clone()),
            _ => extra_properties.push(ExtraItem::Field {
                key: name.clone(),
                value: Some(picked.clone()),
                body: Vec::new(),
                comments: Vec::new(),
            }),
        }
    }
    let delay = match own {
        Some(own) if track_picks(own).delay_ms == picks.delay_ms => own.delay,
        _ => picks
            .delay_ms
            .map(|ms| DocumentTime::from_microseconds(ms.saturating_mul(1000))),
    };
    let mut track = MuxTrackBlock {
        key: picks.key.clone(),
        drop: picks.drop,
        name: picks.name.clone(),
        language: picks.language.clone(),
        default: picks.default,
        forced: picks.forced,
        enabled: picks.enabled,
        hearing_impaired: picks.hearing_impaired,
        visual_impaired: picks.visual_impaired,
        text_descriptions: picks.text_descriptions,
        original: picks.original,
        commentary: picks.commentary,
        delay,
        stretch: picks.stretch.clone(),
        default_duration: picks.default_duration.clone(),
        timestamps: picks.timestamps.clone(),
        character_set: picks.character_set.clone(),
        cues: picks.cues.clone(),
        compression: picks.compression.clone(),
        tags: picks.tags.clone(),
        options: picks.options.clone(),
        extra_properties,
        meta: BlockMeta {
            edited: true,
            ..meta
        },
    };
    let written = encode_block(&HssBlock::MuxTrack(track.clone()));
    keep_comments_of_removed_fields(&mut track.meta, &written);
    track
}

/// Whether the file reads back with these choices, in whatever order the unnamed tracks are.
fn is_kept(document: &HssDocument, blocks: &[HssBlock], picks: &MuxPicks) -> bool {
    let mut header = HssHeader::with_defaults();
    header.meta.edited = true;
    let of_mux = |block: &&HssBlock| is_mux(block) || is_mux_track(block);
    let written = encode_hss(&HssDocument {
        source: document.source.clone(),
        encoding: document.encoding,
        version: document.version,
        read_only: Vec::new(),
        header,
        blocks: blocks.iter().filter(of_mux).cloned().collect(),
    });
    let read = picks_of(&parse_hss(&written).document);
    let named = picks
        .track
        .iter()
        .filter(|track| read.track.contains(track));
    named.count() == picks.track.len()
        && read.track.len() == picks.track.len()
        && MuxPicks {
            track: Vec::new(),
            ..read
        } == MuxPicks {
            track: Vec::new(),
            ..picks.clone()
        }
}
