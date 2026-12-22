use crate::media::{PROJECT_GARBAGE, garbage_pairs};
use hikari_hss::{
    HssBlock, HssDiagnostic, HssDocument, HssId, KaraokeBlock, LineBlock, StyleBlock,
};
use hikari_subtitle::{
    DocumentParts, DocumentTime, Extradata, FormatRecord, IntField, Line, LineId, PropertyRecord,
    Record, Section, SectionKind, Sections, SharedLine, SourceSpan, StyleRecord, SubtitleFormat,
    TextEncoding, TimeField,
};
use std::collections::HashMap;
use std::sync::Arc;

/// The Lines a karaoke block shows after its main line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KaraokePart {
    Kanji,
    Translation,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Origin {
    Own(HssId),
    Karaoke(HssId),
    KaraokePart(HssId, KaraokePart),
    Included {
        id: HssId,
        file: String,
        baseline: Arc<Line>,
    },
}

impl Origin {
    pub(crate) fn id(&self) -> &HssId {
        match self {
            Self::Own(id) | Self::Karaoke(id) | Self::KaraokePart(id, _) => id,
            Self::Included { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct IncludedContent {
    pub styles: Vec<StyleBlock>,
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
    IntField {
        lexeme: value.to_string().into_bytes(),
        value,
    }
}

pub(crate) fn time_field(value: DocumentTime) -> TimeField {
    TimeField {
        lexeme: Vec::new(),
        value,
    }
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

pub(crate) fn info_pairs(hss: &HssDocument) -> Vec<(Vec<u8>, Vec<u8>)> {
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
    pairs
}

/// A style's name as the Document shows it: ASS fields can't hold a comma.
pub(crate) fn shown_style_name(name: &str) -> String {
    name.replace(',', ";")
}

pub(crate) fn style_records(styles: &[StyleBlock]) -> Vec<StyleRecord> {
    styles.iter().map(StyleBlock::to_ass_style_record).collect()
}

pub(crate) fn karaoke_lines(kara: &KaraokeBlock) -> Vec<(Line, Option<KaraokePart>)> {
    let line = |style: &str, text: String| Line {
        comment: kara.comment,
        layer: int_field(kara.layer),
        start: time_field(kara.start),
        end: time_field(kara.end),
        style: shown_style_name(style).into_bytes(),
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
        let text = kara.kanji.iter().map(|g| g.text.as_str()).collect();
        out.push((line(style, text), Some(KaraokePart::Kanji)));
    }
    if let Some(translation) = &kara.translation {
        let style = kara.translation_style.as_deref().unwrap_or(&kara.style);
        out.push((
            line(style, translation.clone()),
            Some(KaraokePart::Translation),
        ));
    }
    out
}

/// The extradata of the file's own Lines that has no field in `.hss`.
pub(crate) type LineData = HashMap<HssId, Vec<Extradata>>;

pub(crate) fn line_data(hss: &HssDocument) -> LineData {
    let mut out = LineData::new();
    for block in &hss.blocks {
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
    line.style = shown_style_name(&block.style).into_bytes();
    line.span = SourceSpan::default();
    line.extra
        .extend(data.get(&block.id).into_iter().flatten().cloned());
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
    let info = properties(info_pairs(hss));
    let garbage = properties(garbage_pairs(&hss.header));

    let mut styles = vec![format_record(&STYLE_FORMAT)];
    styles.extend(
        style_records(&effective_styles(hss, included))
            .into_iter()
            .map(|record| Record::Style(Box::new(record))),
    );

    let mut events = vec![format_record(&EVENT_FORMAT)];
    let mut origins = HashMap::new();
    let mut next_id = 1u64;
    let mut push = |mut line: Line, origin: Origin| {
        let id = LineId(next_id);
        next_id += 1;
        line.id = id;
        origins.insert(id, origin);
        events.push(Record::Line(SharedLine::new(line)));
    };

    for (block, file) in included.map(|i| i.blocks.as_slice()).unwrap_or_default() {
        let Some(id) = block.id() else { continue };
        for (line, _) in block_lines(block, &LineData::new()) {
            let baseline = Arc::new(line.clone());
            push(
                line,
                Origin::Included {
                    id: id.clone(),
                    file: file.clone(),
                    baseline,
                },
            );
        }
    }
    let data = line_data(hss);
    for block in &hss.blocks {
        let (id, karaoke) = match block {
            HssBlock::Line(line) => (&line.id, false),
            HssBlock::Karaoke(kara) => (&kara.id, true),
            _ => continue,
        };
        for (line, part) in block_lines(block, &data) {
            let origin = match (karaoke, part) {
                (false, _) => Origin::Own(id.clone()),
                (true, None) => Origin::Karaoke(id.clone()),
                (true, Some(part)) => Origin::KaraokePart(id.clone(), part),
            };
            push(line, origin);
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
