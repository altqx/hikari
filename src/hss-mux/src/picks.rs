use std::collections::HashSet;

use hikari_hss::{
    BlockMeta, ExtraItem, HssBlock, HssDocument, HssHeader, MuxBlock, MuxChaptersSource,
    MuxTrackBlock, ResolvedDocument, encode_hss, parse_hss,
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

/// Makes `picks` the file's own choices. Blocks that stay keep their comments and unknown fields.
///
/// On an error the document is unchanged.
pub fn set_picks(document: &mut HssDocument, picks: &MuxPicks) -> Result<(), PicksRefusal> {
    if document.is_read_only() {
        return Err(PicksRefusal::ReadOnly);
    }
    if picks_of(document) == *picks {
        return Ok(());
    }
    let mux = mux_block(document, picks);
    let tracks: Vec<HssBlock> = picks
        .track
        .iter()
        .map(|picks| HssBlock::MuxTrack(track_block(document, picks)))
        .collect();
    let new: Vec<HssBlock> = mux.into_iter().map(HssBlock::Mux).chain(tracks).collect();
    if !is_kept(document, &new, picks) {
        return Err(PicksRefusal::NotKept);
    }

    let is_replaced = |block: &HssBlock| matches!(block, HssBlock::Mux(_) | HssBlock::MuxTrack(_));
    let first = document.blocks.iter().position(is_replaced);
    let after_the_others = || {
        let rank = |block: &HssBlock| block.canonical_order() < MUX_ORDER;
        let last = document.blocks.iter().rposition(rank);
        last.map_or(0, |at| at + 1)
    };
    let at = first.unwrap_or_else(after_the_others);
    document.blocks.retain(|block| !is_replaced(block));
    document.blocks.splice(at..at, new);
    Ok(())
}

const MUX_ORDER: u8 = 11;

fn mux_block(document: &HssDocument, picks: &MuxPicks) -> Option<MuxBlock> {
    let own = document.blocks.iter().find_map(|block| match block {
        HssBlock::Mux(mux) => Some(mux.clone()),
        _ => None,
    });
    let has_own = own.is_some();
    let mut mux = own.unwrap_or_else(|| MuxBlock {
        meta: BlockMeta::edited_default(),
        ..MuxBlock::default()
    });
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
    let without_tracks = MuxPicks {
        track: Vec::new(),
        ..picks.clone()
    };
    (has_own || without_tracks != MuxPicks::default()).then_some(mux)
}

fn track_block(document: &HssDocument, picks: &TrackPicks) -> MuxTrackBlock {
    let own = tracks_of(document).find(|track| track.key == picks.key);
    let (mut extra_properties, meta) = own
        .map(|own| (own.extra_properties.clone(), own.meta.clone()))
        .unwrap_or_default();
    let names: HashSet<&String> = picks.properties.keys().collect();
    extra_properties.retain(|item| match item {
        ExtraItem::Field { key, .. } => names.contains(key),
        ExtraItem::Flag { .. } => true,
    });
    for (name, picked) in &picks.properties {
        let same = |item: &&mut ExtraItem| item.key() == name;
        match extra_properties.iter_mut().find(same) {
            Some(ExtraItem::Field { value, .. }) => *value = Some(picked.clone()),
            _ => extra_properties.push(ExtraItem::Field {
                key: name.clone(),
                value: Some(picked.clone()),
                body: Vec::new(),
                comments: Vec::new(),
            }),
        }
    }
    MuxTrackBlock {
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
        delay: picks
            .delay_ms
            .map(|ms| DocumentTime::from_microseconds(ms.saturating_mul(1000))),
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
    }
}

fn is_kept(document: &HssDocument, blocks: &[HssBlock], picks: &MuxPicks) -> bool {
    let mut header = HssHeader::with_defaults();
    header.meta.edited = true;
    let written = encode_hss(&HssDocument {
        source: document.source.clone(),
        encoding: document.encoding,
        version: document.version,
        read_only: Vec::new(),
        header,
        blocks: blocks.to_vec(),
    });
    picks_of(&parse_hss(&written).document) == *picks
}
