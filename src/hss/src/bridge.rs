use hikari_subtitle::{
    DocumentParts, Extradata, FormatRecord, IntField, Line, LineDetails, LineId, LineView,
    OpaqueRecord, Record, Section, SectionKind, Sections, SourceSpan, SubtitleFormat, TimeField,
};
use libhss::ass::{AssEvent, AssEventView};
use libhss::{
    GeneratedAssLine, HssBlock, HssDocument, HssId, KaraokeBlock, KaraokeSources, LineBlock,
    TemplateBlock, TemplaterKind,
};
use std::sync::Arc;

pub fn ass_event_to_line(event: &AssEvent, line_id: LineId) -> Line {
    let mut line = Line {
        id: line_id,
        comment: event.comment,
        layer: IntField::canonical(event.layer),
        start: TimeField::empty(event.start),
        end: TimeField::empty(event.end),
        style: event.style.as_slice().into(),
        actor: event.actor.clone(),
        bookmark: event.bookmark,
        visibility: event.visibility,
        group: event.group,
        margin_left: IntField::canonical(event.margin_left),
        margin_right: IntField::canonical(event.margin_right),
        margin_vertical: IntField::canonical(event.margin_vertical),
        effect: event.effect.clone(),
        text: event.text.clone(),
        unconfirmed: event.unconfirmed,
        unparsed: event.unparsed,
        span: event.span,
        edited: event.edited,
        inserted: event.inserted,
        details: LineDetails {
            speaker: event.speaker.clone(),
            status: event.status,
            forced: event.forced,
            sound: event.sound,
        }
        .into(),
        ..Line::default()
    };
    line.set_outer_groups(event.outer_groups.clone());
    line.set_extradata_ids(event.extradata_ids.clone());
    line.set_generated_from(LineId(event.generated_from));
    line.set_original_span(event.original_span);
    line.set_translation(event.translation.clone());
    line.set_extra(event.extra.clone());
    line
}

pub(crate) fn line_view_to_ass_event_view<'a>(v: &LineView<'a>) -> AssEventView<'a> {
    AssEventView {
        comment: v.comment,
        layer: v.layer,
        start: v.start,
        end: v.end,
        style: v.style,
        actor: v.actor,
        margin_left: v.margin_left,
        margin_right: v.margin_right,
        margin_vertical: v.margin_vertical,
        effect: v.effect,
        text: v.text,
        translation: v.translation,
        bookmark: v.bookmark,
        visibility: v.visibility,
        group: v.group,
        outer_groups: &[],
        extra: &[],
    }
}

pub fn line_to_ass_event(line: &Line) -> AssEvent {
    AssEvent {
        id: line.id.0,
        comment: line.comment,
        layer: line.layer.value,
        start: line.start.value,
        end: line.end.value,
        style: line.style.as_slice().to_vec(),
        actor: line.actor.clone(),
        margin_left: line.margin_left.value,
        margin_right: line.margin_right.value,
        margin_vertical: line.margin_vertical.value,
        effect: line.effect.clone(),
        text: line.text.clone(),
        translation: line.translation().to_vec(),
        bookmark: line.bookmark,
        visibility: line.visibility,
        group: line.group,
        outer_groups: line.outer_groups().to_vec(),
        unconfirmed: line.unconfirmed,
        extradata_ids: line.extradata_ids().to_vec(),
        extra: line.extra().to_vec(),
        generated_from: line.generated_from().0,
        span: line.span,
        original_span: line.original_span(),
        unparsed: line.unparsed,
        inserted: line.inserted,
        edited: line.edited,
        speaker: line.details.speaker.clone(),
        status: line.details.status,
        forced: line.details.forced,
        sound: line.details.sound,
    }
}

pub fn generated_ass_line_from_line(line: &Line) -> GeneratedAssLine {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    GeneratedAssLine {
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
        extradata: line
            .extra()
            .iter()
            .map(|entry: &Extradata| (text(&entry.key), entry.value.clone()))
            .collect(),
        place: None,
    }
}

fn opaque_bytes<'a>(o: &'a OpaqueRecord, source: &'a [u8]) -> &'a [u8] {
    match &o.inserted {
        Some(bytes) => bytes.as_ref(),
        None => {
            if o.span.end() <= source.len() {
                &source[o.span.offset..o.span.end()]
            } else {
                &[]
            }
        }
    }
}

/// The `section:` lines that keep an unknown section, or `None` when its header has no brackets.
pub fn section_body<L: Clone>(section: &Section<L>, source: &[u8]) -> Option<Vec<String>> {
    let header = String::from_utf8_lossy(&section.header).trim().to_owned();
    if !header.starts_with('[') || !header.ends_with(']') {
        return None;
    }
    let mut body = vec![header];
    body.extend(section.records.iter().filter_map(|record| {
        let text = match record {
            Record::Opaque(o) => String::from_utf8_lossy(opaque_bytes(o, source)).into_owned(),
            Record::Property(p) => format!(
                "{}: {}",
                String::from_utf8_lossy(&p.key),
                String::from_utf8_lossy(&p.value)
            ),
            _ => return None,
        };
        (!text.is_empty()).then_some(text)
    }));
    Some(body)
}

pub trait LineBlockSubtitleExt {
    fn to_subtitle_line(&self, line_id: LineId) -> Line;
}

impl LineBlockSubtitleExt for LineBlock {
    fn to_subtitle_line(&self, line_id: LineId) -> Line {
        ass_event_to_line(&self.to_ass_event(line_id.0), line_id)
    }
}

pub trait HssDocumentSubtitleExt {
    fn script_info_records(&self) -> Vec<Record<Line>>;
    fn to_subtitle_parts(&self) -> (DocumentParts<Line>, Vec<(LineId, HssId)>);
}

impl HssDocumentSubtitleExt for HssDocument {
    fn script_info_records(&self) -> Vec<Record<Line>> {
        self.script_info_properties()
            .into_iter()
            .map(|p| Record::Property(Box::new(p)))
            .collect()
    }

    fn to_subtitle_parts(&self) -> (DocumentParts<Line>, Vec<(LineId, HssId)>) {
        let mut sections_vec = Vec::with_capacity(3);
        let info_records = self.script_info_records();
        sections_vec.push(Section {
            kind: SectionKind::ScriptInfo,
            header: b"[Script Info]".to_vec(),
            header_span: None,
            records: info_records.into_iter().collect(),
        });

        let mut style_records = vec![Record::Format(Box::new(FormatRecord {
            fields: [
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
            ]
            .into_iter()
            .map(|f| f.as_bytes().to_vec())
            .collect(),
            span: SourceSpan::default(),
        }))];
        for block in &self.blocks {
            if let HssBlock::Style(s) = block {
                style_records.push(Record::Style(Box::new(s.to_ass_style_record())));
            }
        }
        sections_vec.push(Section {
            kind: SectionKind::Styles,
            header: b"[V4+ Styles]".to_vec(),
            header_span: None,
            records: style_records.into_iter().collect(),
        });

        let mut event_records = vec![Record::Format(Box::new(FormatRecord {
            fields: [
                "Layer", "Start", "End", "Style", "Name", "MarginL", "MarginR", "MarginV",
                "Effect", "Text",
            ]
            .into_iter()
            .map(|f| f.as_bytes().to_vec())
            .collect(),
            span: SourceSpan::default(),
        }))];
        let mut line_ids = Vec::new();
        let mut next_id: u64 = 1;
        for block in &self.blocks {
            if let HssBlock::Line(line) = block {
                let lid = LineId(next_id);
                next_id += 1;
                line_ids.push((lid, line.id.clone()));
                event_records.push(Record::Line(line.to_subtitle_line(lid)));
            }
        }
        sections_vec.push(Section {
            kind: SectionKind::Events,
            header: b"[Events]".to_vec(),
            header_span: None,
            records: event_records.into_iter().collect(),
        });

        let parts = DocumentParts {
            source: Arc::clone(&self.source),
            encoding: self.encoding,
            format: SubtitleFormat::Ass,
            sections: Sections::from(sections_vec),
            extradata: Vec::new(),
            next_line_id: next_id,
            frame_rate: None,
            native: None,
        };
        (parts, line_ids)
    }
}

pub trait KaraokeBlockSubtitleExt {
    fn plain_subtitle_lines(&self) -> Vec<Line>;
    fn template_subtitle_sources(&self) -> Vec<Line>;
}

impl KaraokeBlockSubtitleExt for KaraokeBlock {
    fn plain_subtitle_lines(&self) -> Vec<Line> {
        self.plain_lines()
            .iter()
            .map(|ev| ass_event_to_line(ev, LineId(0)))
            .collect()
    }

    fn template_subtitle_sources(&self) -> Vec<Line> {
        self.template_sources()
            .iter()
            .map(|ev| ass_event_to_line(ev, LineId(0)))
            .collect()
    }
}

pub trait TemplateBlockSubtitleExt {
    fn aegisub_subtitle_lines(&self) -> Vec<Line>;
    fn is_aegisub_subtitle_line(line: &LineView<'_>) -> bool;
    fn from_aegisub_subtitle_line(
        id: HssId,
        line: &LineView<'_>,
        templater: TemplaterKind,
    ) -> TemplateBlock;
    fn set_aegisub_subtitle_line(&mut self, index: usize, line: &Line);
}

impl TemplateBlockSubtitleExt for TemplateBlock {
    fn aegisub_subtitle_lines(&self) -> Vec<Line> {
        self.aegisub_lines()
            .iter()
            .map(|ev| ass_event_to_line(ev, LineId(0)))
            .collect()
    }

    fn is_aegisub_subtitle_line(line: &LineView<'_>) -> bool {
        TemplateBlock::is_aegisub_line(&line_view_to_ass_event_view(line))
    }

    fn from_aegisub_subtitle_line(
        id: HssId,
        line: &LineView<'_>,
        templater: TemplaterKind,
    ) -> TemplateBlock {
        TemplateBlock::from_aegisub_line(id, &line_view_to_ass_event_view(line), templater)
    }

    fn set_aegisub_subtitle_line(&mut self, index: usize, line: &Line) {
        self.set_aegisub_line(index, &line_to_ass_event(line));
    }
}

pub trait KaraokeSourcesSubtitleExt {
    fn of_subtitle_lines<'a>(lines: impl Iterator<Item = LineView<'a>>) -> KaraokeSources;
    fn is_comment_line(&self, line: &LineView<'_>) -> bool;
    fn selects_line(&self, line: &LineView<'_>) -> bool;
    fn has_line(&self, line: &LineView<'_>) -> bool;
}

impl KaraokeSourcesSubtitleExt for KaraokeSources {
    fn of_subtitle_lines<'a>(lines: impl Iterator<Item = LineView<'a>>) -> KaraokeSources {
        KaraokeSources::of(lines.map(|v| line_view_to_ass_event_view(&v)))
    }

    fn is_comment_line(&self, line: &LineView<'_>) -> bool {
        self.is_comment(&line_view_to_ass_event_view(line))
    }

    fn selects_line(&self, line: &LineView<'_>) -> bool {
        self.selects(&line_view_to_ass_event_view(line))
    }

    fn has_line(&self, line: &LineView<'_>) -> bool {
        self.has(&line_view_to_ass_event_view(line))
    }
}
