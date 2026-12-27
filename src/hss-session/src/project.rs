use crate::info::InfoPair;
use crate::line_kinds::LineKind;
use crate::media::{PROJECT_GARBAGE, garbage_pairs};
use crate::tool_info::tool_pairs;
use hikari_hss::{
    GroupBlock, HssBlock, HssDiagnostic, HssDocument, HssDocumentSubtitleExt, HssId, KaraokeBlock,
    LineBlock, LineBlockSubtitleExt, StyleBlock,
};
use hikari_subtitle::{
    DocumentParts, DocumentTime, Extradata, FormatRecord, GroupMarker, IntField, Line, LineId,
    PropertyRecord, Record, Section, SectionKind, Sections, SharedLine, SourceSpan, StyleRecord,
    SubtitleFormat, TextEncoding, TimeField,
};
use std::collections::HashMap;
use std::sync::Arc;

/// The Lines a karaoke block shows after its main line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KaraokePart {
    Kanji,
    Translation,
}

impl KaraokePart {
    /// Its name in the places of generated Lines.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Kanji => "kanji",
            Self::Translation => "translation",
        }
    }
}

/// The block a Document's Line shows.
#[derive(Debug, Clone)]
pub(crate) struct Origin {
    pub id: HssId,
    pub kind: OriginKind,
    /// The innermost group the Line shows in.
    pub group: Option<HssId>,
    /// The Line as the file gave it.
    pub shown: Arc<Line>,
}

/// `block` is an index into the opened file's blocks.
#[derive(Debug, Clone)]
pub(crate) enum OriginKind {
    Own {
        block: usize,
    },
    /// `None` for a Line that wasn't karaoke in the opened file.
    Karaoke {
        block: Option<usize>,
    },
    KaraokePart(KaraokePart),
    Included {
        file: String,
        shows: LineKind,
    },
    /// The Line that names a group. A group split in the file has one for each run.
    Group {
        block: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct IncludedContent {
    pub styles: Vec<StyleBlock>,
    pub style_files: HashMap<String, String>,
    pub blocks: Vec<(HssBlock, String)>,
    pub diagnostics: Vec<HssDiagnostic>,
}

pub(crate) struct Projection {
    pub parts: DocumentParts<SharedLine>,
    pub origins: HashMap<LineId, Origin>,
}

const STYLE_FORMAT: [&str; 23] = [
    "Name",
    "Fontname",
    "Fontsize",
    "PrimaryColour",
    "SecondaryColour",
    "OutlineColour",
    "BackColour",
    "Bold",
    "Italic",
    "Underline",
    "StrikeOut",
    "ScaleX",
    "ScaleY",
    "Spacing",
    "Angle",
    "BorderStyle",
    "Outline",
    "Shadow",
    "Alignment",
    "MarginL",
    "MarginR",
    "MarginV",
    "Encoding",
];

const EVENT_FORMAT: [&str; 10] = [
    "Layer", "Start", "End", "Style", "Name", "MarginL", "MarginR", "MarginV", "Effect", "Text",
];

fn format_record(fields: &[&str]) -> Record<SharedLine> {
    Record::Format(Box::new(FormatRecord {
        fields: fields.iter().map(|f| f.as_bytes().to_vec()).collect(),
        span: SourceSpan::default(),
    }))
}

pub(crate) fn int_field(value: i64) -> IntField {
    IntField::canonical(value)
}

pub(crate) fn time_field(value: DocumentTime) -> TimeField {
    TimeField::empty(value)
}

/// The styles a Document shows: included ones in include order, overridden in place by the file's own.
pub(crate) fn effective_styles(
    hss: &HssDocument,
    included: Option<&IncludedContent>,
) -> Vec<StyleBlock> {
    let mut styles: Vec<StyleBlock> = included.map(|i| i.styles.clone()).unwrap_or_default();
    for block in &hss.blocks {
        if let HssBlock::Style(own) = block {
            match styles.iter_mut().find(|s| s.name == own.name) {
                Some(slot) => *slot = own.clone(),
                None => styles.push(own.clone()),
            }
        }
    }
    styles
}

pub(crate) fn info_pairs(hss: &HssDocument, styles: &[StyleBlock]) -> Vec<InfoPair> {
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = hss
        .script_info_records()
        .into_iter()
        .filter_map(|record| match record {
            Record::Property(p) => Some((p.key, p.value)),
            _ => None,
        })
        .collect();
    for block in &hss.blocks {
        if let HssBlock::Ass(ass) = block {
            for line in &ass.info {
                let (key, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
                pairs.push((
                    key.trim().as_bytes().to_vec(),
                    value.trim_start().as_bytes().to_vec(),
                ));
            }
        }
    }
    pairs.extend(tool_pairs(&hss.blocks, styles, &pairs));
    pairs
}

/// A style's name as the Document shows it: ASS fields can't hold a comma.
pub fn shown_style_name(name: &str) -> String {
    name.replace(',', ";")
}

pub(crate) fn style_records(styles: &[StyleBlock]) -> Vec<StyleRecord> {
    styles.iter().map(StyleBlock::to_ass_style_record).collect()
}

pub(crate) const KANJI_SKIP_KEY: &[u8] = b"_hikari_kanji_skip";

pub(crate) fn karaoke_lines(kara: &KaraokeBlock) -> Vec<(Line, Option<KaraokePart>)> {
    let line = |style: &str, text: String| Line {
        comment: kara.comment,
        layer: int_field(kara.layer),
        start: time_field(kara.start),
        end: time_field(kara.end),
        style: shown_style_name(style).into_bytes().into(),
        actor: kara.actor.as_bytes().to_vec(),
        margin_left: int_field(kara.margin_left),
        margin_right: int_field(kara.margin_right),
        margin_vertical: int_field(kara.margin_vertical),
        effect: kara.effect.as_bytes().to_vec(),
        text: text.into_bytes(),
        edited: true,
        inserted: true,
        ..Line::default()
    };
    let mut out = vec![(line(&kara.style, kara.source_text()), None)];
    if !kara.kanji.is_empty() {
        let style = kara.kanji_style.as_deref().unwrap_or(&kara.style);
        out.push((
            line(style, kara.kanji_source_text()),
            Some(KaraokePart::Kanji),
        ));
    }
    if let Some(translation) = &kara.translation {
        let style = kara.translation_style.as_deref().unwrap_or(&kara.style);
        out.push((
            line(style, translation.clone()),
            Some(KaraokePart::Translation),
        ));
    }
    if kara.kanji_skip {
        for (line, _) in &mut out {
            line.edit_extra(|extra| {
                extra.push(Extradata {
                    key: KANJI_SKIP_KEY.to_vec(),
                    value: b"1".to_vec(),
                });
            });
        }
    }
    out
}

/// The extradata of the file's own Lines that has no field in `.hss`.
pub(crate) type LineData = HashMap<HssId, Vec<Extradata>>;

pub(crate) fn line_data<'a>(blocks: impl Iterator<Item = &'a HssBlock>) -> LineData {
    let mut out = LineData::new();
    for block in blocks {
        if let HssBlock::Ass(ass) = block {
            for entry in &ass.data {
                if let Some(data) = entry.decode() {
                    out.entry(entry.line_id.clone()).or_default().push(data);
                }
            }
        }
    }
    out
}

pub(crate) fn projected_line(block: &LineBlock, data: &LineData) -> Line {
    let mut line = block.to_subtitle_line(LineId(0));
    line.style = shown_style_name(&block.style).into_bytes().into();
    line.span = SourceSpan::default();
    if let Some(entries) = data.get(&block.id)
        && !entries.is_empty()
    {
        line.edit_extra(|extra| extra.extend(entries.iter().cloned()));
    }
    line
}

pub(crate) fn block_lines(block: &HssBlock, data: &LineData) -> Vec<(Line, Option<KaraokePart>)> {
    match block {
        HssBlock::Line(line) => {
            vec![(projected_line(line, data), None)]
        }
        HssBlock::Karaoke(kara) => karaoke_lines(kara),
        _ => Vec::new(),
    }
}

const MAX_GROUP_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy)]
pub(crate) enum GroupSource<'a> {
    Own(usize),
    Included(&'a str),
}

pub(crate) struct Groups<'a> {
    by_id: HashMap<&'a HssId, (GroupSource<'a>, &'a GroupBlock)>,
    open: Vec<&'a HssId>,
}

impl<'a> Groups<'a> {
    pub(crate) fn of(hss: &'a HssDocument, included: Option<&'a IncludedContent>) -> Self {
        let mut by_id = HashMap::new();
        for (block, file) in included.map(|i| i.blocks.as_slice()).unwrap_or_default() {
            if let HssBlock::Group(group) = block {
                by_id.insert(&group.id, (GroupSource::Included(file.as_str()), group));
            }
        }
        for (at, block) in hss.blocks.iter().enumerate() {
            if let HssBlock::Group(group) = block {
                by_id.insert(&group.id, (GroupSource::Own(at), group));
            }
        }
        Self {
            by_id,
            open: Vec::new(),
        }
    }

    pub(crate) fn get(&self, id: &HssId) -> Option<(GroupSource<'a>, &'a GroupBlock)> {
        self.by_id.get(id).copied()
    }

    /// The groups around a member of `innermost`, outermost first. One the file doesn't have ends the chain.
    pub(crate) fn chain(&self, innermost: Option<&HssId>) -> Vec<&'a HssId> {
        let mut chain: Vec<&HssId> = Vec::new();
        let mut next = innermost;
        while let Some((_, group)) = next.and_then(|id| self.by_id.get(id))
            && chain.len() < MAX_GROUP_DEPTH
            && !chain.contains(&&group.id)
        {
            chain.push(&group.id);
            next = group.parent.as_ref();
        }
        chain.reverse();
        chain
    }

    /// Moves to the groups around a member of `innermost` and gives the depth and source of each one entered.
    fn enter(
        &mut self,
        innermost: Option<&HssId>,
    ) -> Vec<(usize, GroupSource<'a>, &'a GroupBlock)> {
        if innermost == self.open.last().copied() {
            return Vec::new();
        }
        let chain = self.chain(innermost);
        let shared = self.open.iter().zip(&chain).take_while(|(a, b)| a == b);
        let entered = (shared.count()..chain.len())
            .map(|depth| {
                let (source, group) = self.by_id[chain[depth]];
                (depth, source, group)
            })
            .collect();
        self.open = chain;
        entered
    }
}

fn in_groups(line: &mut Line, depth: usize, names_one: bool) {
    if depth > 0 || names_one {
        let hidden = line.visibility;
        line.set_group_markers(vec![GroupMarker::Opened; depth], names_one);
        line.visibility = hidden;
    }
}

pub(crate) fn group_line(group: &GroupBlock, style: &str, depth: usize) -> Line {
    let mut line = Line {
        comment: true,
        style: shown_style_name(style).into_bytes().into(),
        text: group.name.as_bytes().to_vec(),
        edited: true,
        inserted: true,
        ..Line::default()
    };
    in_groups(&mut line, depth, true);
    line
}

pub(crate) fn group_origin_kind(source: GroupSource<'_>) -> OriginKind {
    match source {
        GroupSource::Own(block) => OriginKind::Group { block },
        GroupSource::Included(file) => OriginKind::Included {
            file: file.to_owned(),
            shows: LineKind::Group,
        },
    }
}

fn emit_included_blocks<'a>(
    groups: &mut Groups<'a>,
    included: Option<&'a IncludedContent>,
    push: &mut impl FnMut(Line, &HssId, OriginKind, Option<&HssId>),
) {
    let empty_data = LineData::new();
    for (block, file) in included.map(|i| i.blocks.as_slice()).unwrap_or_default() {
        let (id, group, style) = match block {
            HssBlock::Line(line) => (&line.id, &line.group, &line.style),
            HssBlock::Karaoke(kara) => (&kara.id, &kara.group, &kara.style),
            _ => continue,
        };
        for (depth, source, group) in groups.enter(group.as_ref()) {
            let parent = depth.checked_sub(1).map(|outer| groups.open[outer]);
            let line = group_line(group, style, depth);
            push(line, &group.id, group_origin_kind(source), parent);
        }
        let current_group = groups.open.last().copied();
        for (mut line, part) in block_lines(block, &empty_data) {
            in_groups(&mut line, groups.open.len(), false);
            let shows = match (block, part) {
                (_, Some(_)) => LineKind::KaraokePart,
                (HssBlock::Karaoke(_), None) => LineKind::Karaoke,
                _ if line.comment => LineKind::Comment,
                _ => LineKind::Line,
            };
            let file = file.clone();
            push(
                line,
                id,
                OriginKind::Included { file, shows },
                current_group,
            );
        }
    }
}

pub(crate) fn project_included(
    hss: &HssDocument,
    included: Option<&IncludedContent>,
) -> (Vec<(Line, Origin)>, Vec<HssId>) {
    let mut groups = Groups::of(hss, included);
    let mut rows = Vec::new();
    emit_included_blocks(&mut groups, included, &mut |line, id, kind, group| {
        let origin = Origin {
            id: id.clone(),
            kind,
            group: group.cloned(),
            shown: Arc::new(line.clone()),
        };
        rows.push((line, origin));
    });
    let open = groups.open.into_iter().cloned().collect();
    (rows, open)
}

pub(crate) fn project(hss: &HssDocument, included: Option<&IncludedContent>) -> Projection {
    let properties = |pairs: Vec<(Vec<u8>, Vec<u8>)>| -> Vec<Record<SharedLine>> {
        pairs
            .into_iter()
            .map(|(key, value)| {
                Record::Property(Box::new(PropertyRecord {
                    key,
                    value,
                    span: SourceSpan::default(),
                    edited: true,
                    inserted: true,
                }))
            })
            .collect()
    };
    let shown_styles = effective_styles(hss, included);
    let info = properties(info_pairs(hss, &shown_styles));
    let garbage = properties(garbage_pairs(&hss.header));

    let mut styles = vec![format_record(&STYLE_FORMAT)];
    styles.extend(
        style_records(&shown_styles)
            .into_iter()
            .map(|record| Record::Style(Box::new(record))),
    );

    let mut events = vec![format_record(&EVENT_FORMAT)];
    let mut origins = HashMap::new();
    let mut next_id = 1u64;
    let mut push = |mut line: Line, id: &HssId, kind: OriginKind, group: Option<&HssId>| {
        line.id = LineId(next_id);
        next_id += 1;
        let line = SharedLine::new(line);
        let origin = Origin {
            id: id.clone(),
            kind,
            group: group.cloned(),
            shown: line.as_arc().clone(),
        };
        origins.insert(line.id, origin);
        events.push(Record::Line(line));
    };

    let mut groups = Groups::of(hss, included);
    emit_included_blocks(&mut groups, included, &mut push);
    let data = line_data(hss.blocks.iter());
    for (at, block) in hss.blocks.iter().enumerate() {
        let (id, own, group, style) = match block {
            HssBlock::Line(line) => {
                let own = OriginKind::Own { block: at };
                (&line.id, own, &line.group, &line.style)
            }
            HssBlock::Karaoke(kara) => {
                let own = OriginKind::Karaoke { block: Some(at) };
                (&kara.id, own, &kara.group, &kara.style)
            }
            _ => continue,
        };
        for (depth, source, group) in groups.enter(group.as_ref()) {
            let parent = depth.checked_sub(1).map(|outer| groups.open[outer]);
            let line = group_line(group, style, depth);
            push(line, &group.id, group_origin_kind(source), parent);
        }
        let group = groups.open.last().copied();
        for (mut line, part) in block_lines(block, &data) {
            in_groups(&mut line, groups.open.len(), false);
            let kind = part.map_or(own.clone(), OriginKind::KaraokePart);
            push(line, id, kind, group);
        }
    }

    let section = |kind, header: &[u8], records: Vec<Record<SharedLine>>| Section {
        kind,
        header: header.to_vec(),
        header_span: None,
        records: records.into_iter().collect(),
    };
    let mut sections = vec![section(SectionKind::ScriptInfo, b"[Script Info]", info)];
    if !garbage.is_empty() {
        sections.push(section(SectionKind::Unknown, PROJECT_GARBAGE, garbage));
    }
    sections.push(section(SectionKind::Styles, b"[V4+ Styles]", styles));
    sections.push(section(SectionKind::Events, b"[Events]", events));

    Projection {
        parts: DocumentParts {
            source: Arc::from([] as [u8; 0]),
            encoding: TextEncoding::Utf8,
            format: SubtitleFormat::Ass,
            sections: Sections::from(sections),
            extradata: Vec::new(),
            next_line_id: next_id,
            frame_rate: None,
            native: None,
        },
        origins,
    }
}
