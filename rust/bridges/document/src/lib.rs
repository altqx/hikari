use cxx::SharedPtr;
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_bridge_guard::{Panicked, guard};
use hikari_subtitle::{
    Arranged, AttachmentKind, Diagnostic, DiagnosticKind, Document, DocumentParts, DocumentTime,
    Extradata, ExtradataEntry, FormatRecord, FrameRate, GroupMarker, History, Jump, Line,
    LineFields, LineId, LinePayload, LineView, LineVisibility, OpaqueRecord, PropertyRecord,
    PropertySlot, Provenance, Record, Section, SectionKind, Severity, SourceSpan, StepSelection,
    StyleRecord, StyleSlot, SubtitleFormat, TextEncoding,
};
use std::sync::Arc;

#[cxx::bridge(namespace = "hikari::rust::document")]
mod ffi {
    #[derive(Clone, Copy, Default)]
    struct Span {
        offset: usize,
        length: usize,
        terminator_length: usize,
    }

    struct LineFieldsView<'a> {
        id: u64,
        comment: bool,
        layer: i64,
        start_us: i64,
        end_us: i64,
        style: &'a [u8],
        actor: &'a [u8],
        bookmark: bool,
        visibility: u8,
        group: u8,
        margin_left: i64,
        margin_right: i64,
        margin_vertical: i64,
        effect: &'a [u8],
        text: &'a [u8],
        span: Span,
        edited: bool,
        inserted: bool,
        has_original_span: bool,
        original_span: Span,
        translation: &'a [u8],
        unconfirmed: bool,
        extradata_ids: &'a [u32],
        has_start_frame: bool,
        start_frame: i64,
        has_end_frame: bool,
        end_frame: i64,
    }

    struct ExtraPair {
        key: Vec<u8>,
        value: Vec<u8>,
    }

    struct LineParts<'a> {
        id: u64,
        comment: bool,
        unparsed: bool,
        layer: &'a [u8],
        layer_value: i64,
        start: &'a [u8],
        start_us: i64,
        end: &'a [u8],
        end_us: i64,
        style: &'a [u8],
        actor: &'a [u8],
        bookmark: bool,
        visibility: u8,
        group: u8,
        outer_groups: &'a [u8],
        margin_left: &'a [u8],
        margin_left_value: i64,
        margin_right: &'a [u8],
        margin_right_value: i64,
        margin_vertical: &'a [u8],
        margin_vertical_value: i64,
        effect: &'a [u8],
        text: &'a [u8],
        span: Span,
        edited: bool,
        inserted: bool,
        has_original_span: bool,
        original_span: Span,
        translation: &'a [u8],
        unconfirmed: bool,
        change_version: u64,
        generated_from: u64,
        extradata_ids: &'a [u32],
        extra: Vec<ExtraPair>,
    }

    struct Bytes {
        data: Vec<u8>,
    }

    struct OptionalBytes {
        present: bool,
        data: Vec<u8>,
    }

    struct DiagnosticOut {
        severity: u8,
        kind: u8,
        offset: usize,
        excerpt: Vec<u8>,
    }

    struct ExtradataOut {
        id: u32,
        key: Vec<u8>,
        value: Vec<u8>,
    }

    struct SectionInfo {
        kind: u8,
        header: Vec<u8>,
        has_header_span: bool,
        header_span: Span,
        record_count: usize,
    }

    /// One record of a section. `kind`: 0 Line, 1 Style, 2 Property, 3 Format, 4 Opaque. `line` is the Line's
    /// address, valid while the Document is unchanged.
    struct RecordInfo {
        kind: u8,
        line: usize,
        span: Span,
        name: Vec<u8>,
        key: Vec<u8>,
        value: Vec<u8>,
        edited: bool,
        inserted: bool,
        has_inserted_text: bool,
        inserted_text: Vec<u8>,
        field_count: usize,
    }

    /// A record handed in by a C++ builder; `kind` as in [`RecordInfo`].
    struct RecordIn {
        kind: u8,
        line: SharedPtr<LineRecord>,
        span: Span,
        name: Vec<u8>,
        key: Vec<u8>,
        value: Vec<u8>,
        fields: Vec<Bytes>,
        edited: bool,
        inserted: bool,
        has_inserted_text: bool,
        inserted_text: Vec<u8>,
    }

    struct ArrangeEntry {
        id: u64,
        line: SharedPtr<LineRecord>,
    }

    struct StyleSlotIn {
        from: i64,
        has_fields: bool,
        fields: Vec<Bytes>,
    }

    struct PropertySlotIn {
        from: i64,
        has_property: bool,
        key: Vec<u8>,
        value: Vec<u8>,
    }

    struct SelectionData {
        active: u64,
        selected: Vec<u64>,
        anchor: u64,
        extent: u64,
    }

    struct StepInfo {
        name: Vec<u8>,
        active: u64,
        active_row: usize,
        content: u64,
        touched_lines: usize,
        touched_row: usize,
    }

    /// `kind`: 0 refused, 1 stayed, 2 moved to `selection`.
    struct JumpOut {
        kind: u8,
        selection: SelectionData,
    }

    struct Loaded {
        document: Box<DocumentCore>,
        diagnostics: Vec<DiagnosticOut>,
    }

    #[derive(Default)]
    struct FrameRateData {
        present: bool,
        numerator: i64,
        denominator: i64,
        provenance: u8,
    }

    // SAFETY: the declarations match document_lines.h and the LineRecord in hikari/core/line_record.h.
    unsafe extern "C++" {
        include!("hikari/rust/document_lines.h");

        #[namespace = "hikari::core"]
        type LineRecord;

        fn line_view(line: &LineRecord) -> LineFieldsView<'_>;
        fn line_outer_groups(line: &LineRecord) -> Vec<u8>;
        fn line_extra_count(line: &LineRecord) -> usize;
        fn line_extra_key(line: &LineRecord, index: usize) -> &[u8];
        fn line_extra_value(line: &LineRecord, index: usize) -> &[u8];
        fn line_inserted_as(line: &LineRecord, id: u64, offset: usize) -> SharedPtr<LineRecord>;
        fn line_heap_bytes(line: &LineRecord) -> usize;
        fn line_from_parts(parts: &LineParts<'_>) -> SharedPtr<LineRecord>;
    }

    extern "Rust" {
        type DocumentCore;
        type HistoryCore;

        fn load_ass_document(bytes: &[u8]) -> Result<Loaded>;
        fn new_document(
            source: &[u8],
            encoding: u8,
            format: u8,
            next_line_id: u64,
        ) -> Result<Box<DocumentCore>>;
        fn push_section(
            document: &mut DocumentCore,
            kind: u8,
            header: &[u8],
            has_header_span: bool,
            header_span: Span,
        ) -> Result<()>;
        fn push_record(document: &mut DocumentCore, record: RecordIn) -> Result<()>;
        fn push_extradata(
            document: &mut DocumentCore,
            id: u32,
            key: &[u8],
            value: &[u8],
        ) -> Result<()>;
        fn clone_document(document: &DocumentCore) -> Box<DocumentCore>;

        fn encode(
            document: &DocumentCore,
            renderer: bool,
            hide_original_on_video: bool,
        ) -> Result<Vec<u8>>;
        fn source(document: &DocumentCore) -> &[u8];
        fn encoding(document: &DocumentCore) -> u8;
        fn format(document: &DocumentCore) -> u8;
        fn set_format(document: &mut DocumentCore, format: u8);
        fn frame_rate(document: &DocumentCore) -> FrameRateData;
        fn set_frame_rate(document: &mut DocumentCore, rate: FrameRateData);
        fn next_line_id(document: &DocumentCore) -> u64;
        fn extradata(document: &DocumentCore) -> Vec<ExtradataOut>;

        fn line_addresses(document: &DocumentCore) -> Vec<usize>;
        fn line_address(document: &DocumentCore, id: u64) -> usize;
        fn line_row(document: &DocumentCore, id: u64) -> i64;
        fn section_count(document: &DocumentCore) -> usize;
        fn section_info(document: &DocumentCore, section: usize) -> SectionInfo;
        fn record_info(document: &DocumentCore, section: usize, record: usize) -> RecordInfo;
        fn record_field(
            document: &DocumentCore,
            section: usize,
            record: usize,
            field: usize,
        ) -> &[u8];

        fn replace_line(document: &mut DocumentCore, line: SharedPtr<LineRecord>) -> Result<bool>;
        fn insert_line_after(
            document: &mut DocumentCore,
            after: u64,
            line: SharedPtr<LineRecord>,
        ) -> Result<u64>;
        fn insert_line_before(
            document: &mut DocumentCore,
            before: u64,
            line: SharedPtr<LineRecord>,
        ) -> Result<u64>;
        fn append_line(document: &mut DocumentCore, line: SharedPtr<LineRecord>) -> Result<u64>;
        fn remove_line(document: &mut DocumentCore, id: u64) -> Result<bool>;
        fn remove_lines(document: &mut DocumentCore, ids: &[u64]) -> Result<usize>;
        fn move_line(document: &mut DocumentCore, id: u64, before: u64) -> Result<bool>;
        fn arrange_lines(document: &mut DocumentCore, order: Vec<ArrangeEntry>) -> Result<bool>;

        fn script_info(document: &DocumentCore, key: &[u8]) -> OptionalBytes;
        fn set_script_info(document: &mut DocumentCore, key: &[u8], value: &[u8]) -> Result<bool>;
        fn remove_script_info(document: &mut DocumentCore, key: &[u8]) -> Result<bool>;
        fn hikari_property(document: &DocumentCore, key: &[u8]) -> OptionalBytes;
        fn set_hikari_property(
            document: &mut DocumentCore,
            key: &[u8],
            value: &[u8],
        ) -> Result<bool>;
        fn project_garbage(document: &DocumentCore, key: &[u8]) -> OptionalBytes;
        fn set_project_garbage(
            document: &mut DocumentCore,
            key: &[u8],
            value: &[u8],
        ) -> Result<bool>;
        fn remove_project_garbage(document: &mut DocumentCore, key: &[u8]) -> Result<bool>;
        fn append_style(document: &mut DocumentCore, fields: Vec<Bytes>) -> Result<bool>;
        fn remove_style(document: &mut DocumentCore, name: &[u8]) -> Result<bool>;
        fn edit_style(
            document: &mut DocumentCore,
            index: usize,
            fields: Vec<Bytes>,
        ) -> Result<bool>;
        fn rearrange_styles(document: &mut DocumentCore, slots: Vec<StyleSlotIn>) -> Result<bool>;
        fn rearrange_script_info(
            document: &mut DocumentCore,
            slots: Vec<PropertySlotIn>,
        ) -> Result<bool>;
        fn add_attachment(
            document: &mut DocumentCore,
            graphic: bool,
            name: &[u8],
            bytes: &[u8],
        ) -> Result<bool>;
        fn remove_attachment(document: &mut DocumentCore, index: usize) -> Result<bool>;

        fn new_history(document: Box<DocumentCore>, name: &[u8]) -> Box<HistoryCore>;
        fn history_document(history: &HistoryCore, step: usize) -> &DocumentCore;
        fn history_document_mut(history: &mut HistoryCore) -> &mut DocumentCore;
        fn history_len(history: &HistoryCore) -> usize;
        fn history_cursor(history: &HistoryCore) -> usize;
        fn history_content(history: &HistoryCore, step: usize) -> u64;
        fn history_index_of(history: &HistoryCore, content: u64) -> i64;
        fn history_dropped(history: &HistoryCore) -> usize;
        fn history_push(
            history: &mut HistoryCore,
            document: Box<DocumentCore>,
            name: &[u8],
            selection: SelectionData,
            amending: u64,
        ) -> Result<()>;
        fn history_undo(history: &mut HistoryCore) -> JumpOut;
        fn history_redo(history: &mut HistoryCore) -> JumpOut;
        fn history_go_to(history: &mut HistoryCore, step: usize) -> JumpOut;
        fn history_fold(
            history: &mut HistoryCore,
            base: u64,
            last: u64,
            name: &[u8],
        ) -> Result<bool>;
        fn history_steps(history: &HistoryCore) -> Vec<StepInfo>;
        fn history_step(history: &HistoryCore, step: usize) -> StepInfo;
    }
}

/// A C++ `LineRecord`, shared and never changed in place, with the fields a save reads for every Line kept on the
/// Rust side.
#[derive(Clone)]
pub struct CxxLine {
    record: SharedPtr<ffi::LineRecord>,
    id: LineId,
    span_offset: usize,
    span_length: usize,
    span_terminator: u8,
    plain: bool,
}

impl CxxLine {
    fn new(record: SharedPtr<ffi::LineRecord>) -> Self {
        let line = record
            .as_ref()
            .expect("the C++ side never hands in a null Line");
        let v = view_of(line);
        let (id, span) = (v.id, v.span);
        let plain = !v.edited
            && !v.inserted
            && v.original_span.is_none()
            && v.translation.is_empty()
            && !v.unconfirmed
            && v.extradata_ids.is_empty()
            && ffi::line_extra_count(line) == 0;
        Self {
            record,
            id,
            span_offset: span.offset,
            span_length: span.length,
            span_terminator: span.terminator_length,
            plain,
        }
    }

    fn record(&self) -> &ffi::LineRecord {
        self.record
            .as_ref()
            .expect("the C++ side never hands in a null Line")
    }

    fn address(&self) -> usize {
        std::ptr::from_ref(self.record()).addr()
    }
}

fn span_in(span: ffi::Span) -> SourceSpan {
    SourceSpan {
        offset: span.offset,
        length: span.length,
        terminator_length: span.terminator_length.min(usize::from(u8::MAX)) as u8,
    }
}

fn span_out(span: SourceSpan) -> ffi::Span {
    ffi::Span {
        offset: span.offset,
        length: span.length,
        terminator_length: usize::from(span.terminator_length),
    }
}

fn visibility_in(value: u8) -> LineVisibility {
    match value {
        1 => LineVisibility::Hidden,
        2 => LineVisibility::VisibleBlock,
        _ => LineVisibility::Visible,
    }
}

fn visibility_out(value: LineVisibility) -> u8 {
    match value {
        LineVisibility::Visible => 0,
        LineVisibility::Hidden => 1,
        LineVisibility::VisibleBlock => 2,
    }
}

fn marker_in(value: u8) -> GroupMarker {
    match value {
        1 => GroupMarker::Description,
        2 => GroupMarker::Opened,
        3 => GroupMarker::Closed,
        _ => GroupMarker::None,
    }
}

fn marker_out(value: GroupMarker) -> u8 {
    match value {
        GroupMarker::None => 0,
        GroupMarker::Description => 1,
        GroupMarker::Opened => 2,
        GroupMarker::Closed => 3,
    }
}

fn view_of(record: &ffi::LineRecord) -> LineView<'_> {
    let v = ffi::line_view(record);
    LineView {
        id: LineId(v.id),
        comment: v.comment,
        layer: v.layer,
        start: DocumentTime::from_microseconds(v.start_us),
        end: DocumentTime::from_microseconds(v.end_us),
        style: v.style,
        actor: v.actor,
        bookmark: v.bookmark,
        visibility: visibility_in(v.visibility),
        group: marker_in(v.group),
        margin_left: v.margin_left,
        margin_right: v.margin_right,
        margin_vertical: v.margin_vertical,
        effect: v.effect,
        text: v.text,
        span: span_in(v.span),
        edited: v.edited,
        inserted: v.inserted,
        original_span: v.has_original_span.then(|| span_in(v.original_span)),
        translation: v.translation,
        unconfirmed: v.unconfirmed,
        extradata_ids: v.extradata_ids,
        start_frame: v.has_start_frame.then_some(v.start_frame),
        end_frame: v.has_end_frame.then_some(v.end_frame),
    }
}

impl LineFields for CxxLine {
    fn view(&self) -> LineView<'_> {
        view_of(self.record())
    }

    fn id(&self) -> LineId {
        self.id
    }

    fn span(&self) -> SourceSpan {
        SourceSpan {
            offset: self.span_offset,
            length: self.span_length,
            terminator_length: self.span_terminator,
        }
    }

    fn is_plain(&self) -> bool {
        self.plain
    }

    fn outer_groups(&self) -> impl Iterator<Item = GroupMarker> {
        ffi::line_outer_groups(self.record())
            .into_iter()
            .map(marker_in)
    }

    fn extra(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        let record = self.record();
        (0..ffi::line_extra_count(record)).map(move |i| {
            (
                ffi::line_extra_key(record, i),
                ffi::line_extra_value(record, i),
            )
        })
    }
}

impl LinePayload for CxxLine {
    fn inserted_as(&self, id: LineId, offset: usize) -> Self {
        CxxLine::new(ffi::line_inserted_as(self.record(), id.0, offset))
    }

    fn heap_bytes(&self) -> usize {
        ffi::line_heap_bytes(self.record())
    }
}

fn to_cxx(line: &Line) -> CxxLine {
    let outer: Vec<u8> = line.outer_groups.iter().copied().map(marker_out).collect();
    let parts = ffi::LineParts {
        id: line.id.0,
        comment: line.comment,
        unparsed: line.unparsed,
        layer: &line.layer.lexeme,
        layer_value: line.layer.value,
        start: &line.start.lexeme,
        start_us: line.start.value.microseconds(),
        end: &line.end.lexeme,
        end_us: line.end.value.microseconds(),
        style: &line.style,
        actor: &line.actor,
        bookmark: line.bookmark,
        visibility: visibility_out(line.visibility),
        group: marker_out(line.group),
        outer_groups: &outer,
        margin_left: &line.margin_left.lexeme,
        margin_left_value: line.margin_left.value,
        margin_right: &line.margin_right.lexeme,
        margin_right_value: line.margin_right.value,
        margin_vertical: &line.margin_vertical.lexeme,
        margin_vertical_value: line.margin_vertical.value,
        effect: &line.effect,
        text: &line.text,
        span: span_out(line.span),
        edited: line.edited,
        inserted: line.inserted,
        has_original_span: line.original_span.is_some(),
        original_span: span_out(line.original_span.unwrap_or_default()),
        translation: &line.translation,
        unconfirmed: line.unconfirmed,
        change_version: line.change_version,
        generated_from: line.generated_from.0,
        extradata_ids: &line.extradata_ids,
        extra: line
            .extra
            .iter()
            .map(|e| ffi::ExtraPair {
                key: e.key.clone(),
                value: e.value.clone(),
            })
            .collect(),
    };
    CxxLine::new(ffi::line_from_parts(&parts))
}

#[repr(transparent)]
pub struct DocumentCore(Document<CxxLine>);

pub struct HistoryCore(History<CxxLine>);

fn section_kind_in(kind: u8) -> SectionKind {
    match kind {
        1 => SectionKind::ScriptInfo,
        2 => SectionKind::Styles,
        3 => SectionKind::SsaStyles,
        4 => SectionKind::Events,
        5 => SectionKind::Fonts,
        6 => SectionKind::Graphics,
        7 => SectionKind::Unknown,
        8 => SectionKind::Hikari,
        9 => SectionKind::Cues,
        10 => SectionKind::AegisubExtradata,
        _ => SectionKind::Preamble,
    }
}

fn section_kind_out(kind: SectionKind) -> u8 {
    match kind {
        SectionKind::Preamble => 0,
        SectionKind::ScriptInfo => 1,
        SectionKind::Styles => 2,
        SectionKind::SsaStyles => 3,
        SectionKind::Events => 4,
        SectionKind::Fonts => 5,
        SectionKind::Graphics => 6,
        SectionKind::Unknown => 7,
        SectionKind::Hikari => 8,
        SectionKind::Cues => 9,
        SectionKind::AegisubExtradata => 10,
    }
}

fn format_in(format: u8) -> SubtitleFormat {
    match format {
        0 => SubtitleFormat::PlainText,
        2 => SubtitleFormat::Srt,
        3 => SubtitleFormat::TmPlayer,
        4 => SubtitleFormat::MicroDvd,
        5 => SubtitleFormat::Mpl2,
        _ => SubtitleFormat::Ass,
    }
}

fn diagnostic_out(d: &Diagnostic) -> ffi::DiagnosticOut {
    let severity = match d.severity {
        Severity::Info => 0,
        Severity::Warning => 1,
        Severity::Error => 2,
    };
    let kind = match d.kind {
        DiagnosticKind::InvalidUtf8 => 0,
        DiagnosticKind::UnsupportedEncoding => 1,
        DiagnosticKind::MalformedTime => 2,
        DiagnosticKind::MalformedEvent => 3,
        DiagnosticKind::MalformedPair => 4,
        DiagnosticKind::RepeatedSection => 5,
        DiagnosticKind::UnknownSection => 6,
        DiagnosticKind::SsaStyles => 7,
    };
    ffi::DiagnosticOut {
        severity,
        kind,
        offset: d.byte_offset,
        excerpt: d.excerpt.clone(),
    }
}

fn to_cxx_parts(parts: DocumentParts<Box<Line>>) -> DocumentParts<CxxLine> {
    DocumentParts {
        source: parts.source,
        encoding: parts.encoding,
        format: parts.format,
        sections: parts
            .sections
            .into_iter()
            .map(|section| Section {
                kind: section.kind,
                header: section.header,
                header_span: section.header_span,
                records: section
                    .records
                    .map_into(|record| record.map_line(|line| to_cxx(&line))),
            })
            .collect(),
        extradata: parts.extradata,
        next_line_id: parts.next_line_id,
        frame_rate: parts.frame_rate,
    }
}

fn load_ass_document(bytes: &[u8]) -> Result<ffi::Loaded, Panicked> {
    guard(|| {
        let loaded = load_ass(bytes);
        ffi::Loaded {
            diagnostics: loaded.diagnostics.iter().map(diagnostic_out).collect(),
            document: Box::new(DocumentCore(Document::new(to_cxx_parts(loaded.document)))),
        }
    })
}

fn new_document(
    source: &[u8],
    encoding: u8,
    format: u8,
    next_line_id: u64,
) -> Result<Box<DocumentCore>, Panicked> {
    guard(|| {
        Box::new(DocumentCore(Document::new(DocumentParts {
            source: Arc::from(source),
            encoding: if encoding == 1 {
                TextEncoding::Utf8WithBom
            } else {
                TextEncoding::Utf8
            },
            format: format_in(format),
            sections: Default::default(),
            extradata: Vec::new(),
            next_line_id,
            frame_rate: None,
        })))
    })
}

fn push_section(
    document: &mut DocumentCore,
    kind: u8,
    header: &[u8],
    has_header_span: bool,
    header_span: ffi::Span,
) -> Result<(), Panicked> {
    guard(|| {
        document.0.push_section(Section {
            kind: section_kind_in(kind),
            header: header.to_vec(),
            header_span: has_header_span.then(|| span_in(header_span)),
            records: Default::default(),
        });
    })
}

fn push_record(document: &mut DocumentCore, record: ffi::RecordIn) -> Result<(), Panicked> {
    guard(move || {
        let span = span_in(record.span);
        let fields = || {
            record
                .fields
                .iter()
                .map(|b| b.data.clone())
                .collect::<Vec<_>>()
        };
        let pushed = match record.kind {
            0 => Record::Line(CxxLine::new(record.line.clone())),
            1 => Record::Style(Box::new(StyleRecord {
                name: record.name.clone(),
                fields: fields(),
                span,
                inserted: record.inserted,
                edited: record.edited,
            })),
            2 => Record::Property(Box::new(PropertyRecord {
                key: record.key.clone(),
                value: record.value.clone(),
                span,
                edited: record.edited,
                inserted: record.inserted,
            })),
            3 => Record::Format(Box::new(FormatRecord {
                fields: fields(),
                span,
            })),
            _ => Record::Opaque(OpaqueRecord {
                span,
                inserted: record
                    .has_inserted_text
                    .then(|| record.inserted_text.clone().into_boxed_slice()),
            }),
        };
        document.0.push_record(pushed);
    })
}

fn push_extradata(
    document: &mut DocumentCore,
    id: u32,
    key: &[u8],
    value: &[u8],
) -> Result<(), Panicked> {
    guard(|| {
        document.0.push_extradata(ExtradataEntry {
            id,
            data: Extradata {
                key: key.to_vec(),
                value: value.to_vec(),
            },
        })
    })
}

fn clone_document(document: &DocumentCore) -> Box<DocumentCore> {
    Box::new(DocumentCore(document.0.clone()))
}

fn encode(
    document: &DocumentCore,
    renderer: bool,
    hide_original_on_video: bool,
) -> Result<Vec<u8>, Panicked> {
    guard(|| {
        encode_ass(
            document.0.parts(),
            SaveOptions {
                hide_original_on_video,
                renderer,
            },
        )
    })
}

fn source(document: &DocumentCore) -> &[u8] {
    &document.0.parts().source
}

fn encoding(document: &DocumentCore) -> u8 {
    u8::from(document.0.parts().encoding == TextEncoding::Utf8WithBom)
}

fn format(document: &DocumentCore) -> u8 {
    document.0.parts().format as u8
}

fn set_format(document: &mut DocumentCore, format: u8) {
    document.0.set_format(format_in(format));
}

fn frame_rate(document: &DocumentCore) -> ffi::FrameRateData {
    document
        .0
        .parts()
        .frame_rate
        .map_or(ffi::FrameRateData::default(), |rate| ffi::FrameRateData {
            present: true,
            numerator: rate.numerator,
            denominator: rate.denominator,
            provenance: rate.provenance as u8,
        })
}

fn set_frame_rate(document: &mut DocumentCore, rate: ffi::FrameRateData) {
    document.0.set_frame_rate(rate.present.then_some(FrameRate {
        numerator: rate.numerator,
        denominator: rate.denominator,
        provenance: match rate.provenance {
            0 => Provenance::Exact,
            1 => Provenance::Estimated,
            _ => Provenance::Unknown,
        },
    }));
}

fn next_line_id(document: &DocumentCore) -> u64 {
    document.0.parts().next_line_id
}

fn extradata(document: &DocumentCore) -> Vec<ffi::ExtradataOut> {
    document
        .0
        .parts()
        .extradata
        .iter()
        .map(|e| ffi::ExtradataOut {
            id: e.id,
            key: e.data.key.clone(),
            value: e.data.value.clone(),
        })
        .collect()
}

fn line_addresses(document: &DocumentCore) -> Vec<usize> {
    document.0.lines().map(CxxLine::address).collect()
}

fn line_address(document: &DocumentCore, id: u64) -> usize {
    document.0.line(LineId(id)).map_or(0, CxxLine::address)
}

fn line_row(document: &DocumentCore, id: u64) -> i64 {
    document.0.row(LineId(id)).map_or(-1, |row| row as i64)
}

fn section_count(document: &DocumentCore) -> usize {
    document.0.parts().sections.len()
}

fn section_info(document: &DocumentCore, section: usize) -> ffi::SectionInfo {
    let s = &document.0.parts().sections[section];
    ffi::SectionInfo {
        kind: section_kind_out(s.kind),
        header: s.header.clone(),
        has_header_span: s.header_span.is_some(),
        header_span: span_out(s.header_span.unwrap_or_default()),
        record_count: s.records.len(),
    }
}

fn record_info(document: &DocumentCore, section: usize, record: usize) -> ffi::RecordInfo {
    let mut info = ffi::RecordInfo {
        kind: 4,
        line: 0,
        span: ffi::Span::default(),
        name: Vec::new(),
        key: Vec::new(),
        value: Vec::new(),
        edited: false,
        inserted: false,
        has_inserted_text: false,
        inserted_text: Vec::new(),
        field_count: 0,
    };
    let Some(r) = document.0.parts().sections[section].records.get(record) else {
        return info;
    };
    match r {
        Record::Line(line) => {
            info.kind = 0;
            info.line = line.address();
        }
        Record::Style(s) => {
            info.kind = 1;
            info.span = span_out(s.span);
            info.name = s.name.clone();
            info.field_count = s.fields.len();
            info.edited = s.edited;
            info.inserted = s.inserted;
        }
        Record::Property(p) => {
            info.kind = 2;
            info.span = span_out(p.span);
            info.key = p.key.clone();
            info.value = p.value.clone();
            info.edited = p.edited;
            info.inserted = p.inserted;
        }
        Record::Format(f) => {
            info.kind = 3;
            info.span = span_out(f.span);
            info.field_count = f.fields.len();
        }
        Record::Opaque(o) => {
            info.span = span_out(o.span);
            info.has_inserted_text = o.inserted.is_some();
            info.inserted_text = o.inserted.as_deref().map_or_else(Vec::new, <[u8]>::to_vec);
        }
    }
    info
}

fn record_field(document: &DocumentCore, section: usize, record: usize, field: usize) -> &[u8] {
    match document.0.parts().sections[section].records.get(record) {
        Some(Record::Style(s)) => s.fields.get(field).map_or(&[], Vec::as_slice),
        Some(Record::Format(f)) => f.fields.get(field).map_or(&[], Vec::as_slice),
        _ => &[],
    }
}

fn replace_line(
    document: &mut DocumentCore,
    line: SharedPtr<ffi::LineRecord>,
) -> Result<bool, Panicked> {
    guard(|| document.0.replace_line(CxxLine::new(line)))
}

fn insert_line_after(
    document: &mut DocumentCore,
    after: u64,
    line: SharedPtr<ffi::LineRecord>,
) -> Result<u64, Panicked> {
    guard(|| {
        document
            .0
            .insert_line_after(LineId(after), &CxxLine::new(line))
            .map_or(0, |id| id.0)
    })
}

fn insert_line_before(
    document: &mut DocumentCore,
    before: u64,
    line: SharedPtr<ffi::LineRecord>,
) -> Result<u64, Panicked> {
    guard(|| {
        document
            .0
            .insert_line_before(LineId(before), &CxxLine::new(line))
            .map_or(0, |id| id.0)
    })
}

fn append_line(
    document: &mut DocumentCore,
    line: SharedPtr<ffi::LineRecord>,
) -> Result<u64, Panicked> {
    guard(|| {
        document
            .0
            .append_line(&CxxLine::new(line))
            .map_or(0, |id| id.0)
    })
}

fn remove_line(document: &mut DocumentCore, id: u64) -> Result<bool, Panicked> {
    guard(|| document.0.remove_line(LineId(id)))
}

fn remove_lines(document: &mut DocumentCore, ids: &[u64]) -> Result<usize, Panicked> {
    guard(|| {
        let doomed: std::collections::HashSet<u64> = ids.iter().copied().collect();
        document
            .0
            .remove_lines_if(|line| doomed.contains(&line.id().0))
    })
}

fn move_line(document: &mut DocumentCore, id: u64, before: u64) -> Result<bool, Panicked> {
    guard(|| {
        document
            .0
            .move_line(LineId(id), (before != 0).then_some(LineId(before)))
    })
}

fn arrange_lines(
    document: &mut DocumentCore,
    order: Vec<ffi::ArrangeEntry>,
) -> Result<bool, Panicked> {
    guard(move || {
        let order = order
            .into_iter()
            .map(|entry| {
                if entry.line.is_null() {
                    Arranged::Keep(LineId(entry.id))
                } else {
                    Arranged::New(CxxLine::new(entry.line))
                }
            })
            .collect();
        document.0.arrange_lines(order)
    })
}

fn optional(value: Option<&[u8]>) -> ffi::OptionalBytes {
    ffi::OptionalBytes {
        present: value.is_some(),
        data: value.map(<[u8]>::to_vec).unwrap_or_default(),
    }
}

fn script_info(document: &DocumentCore, key: &[u8]) -> ffi::OptionalBytes {
    optional(document.0.script_info(key))
}

fn set_script_info(
    document: &mut DocumentCore,
    key: &[u8],
    value: &[u8],
) -> Result<bool, Panicked> {
    guard(|| document.0.set_script_info(key, value.to_vec()))
}

fn remove_script_info(document: &mut DocumentCore, key: &[u8]) -> Result<bool, Panicked> {
    guard(|| document.0.remove_script_info(key))
}

fn hikari_property(document: &DocumentCore, key: &[u8]) -> ffi::OptionalBytes {
    optional(document.0.hikari_property(key))
}

fn set_hikari_property(
    document: &mut DocumentCore,
    key: &[u8],
    value: &[u8],
) -> Result<bool, Panicked> {
    guard(|| document.0.set_hikari_property(key, value.to_vec()))
}

fn project_garbage(document: &DocumentCore, key: &[u8]) -> ffi::OptionalBytes {
    optional(document.0.project_garbage(key).as_deref())
}

fn set_project_garbage(
    document: &mut DocumentCore,
    key: &[u8],
    value: &[u8],
) -> Result<bool, Panicked> {
    guard(|| document.0.set_project_garbage(key, value.to_vec()))
}

fn remove_project_garbage(document: &mut DocumentCore, key: &[u8]) -> Result<bool, Panicked> {
    guard(|| document.0.remove_project_garbage(key))
}

fn bytes_in(fields: Vec<ffi::Bytes>) -> Vec<Vec<u8>> {
    fields.into_iter().map(|b| b.data).collect()
}

fn append_style(document: &mut DocumentCore, fields: Vec<ffi::Bytes>) -> Result<bool, Panicked> {
    guard(move || document.0.append_style(bytes_in(fields)))
}

fn remove_style(document: &mut DocumentCore, name: &[u8]) -> Result<bool, Panicked> {
    guard(|| document.0.remove_style(name))
}

fn edit_style(
    document: &mut DocumentCore,
    index: usize,
    fields: Vec<ffi::Bytes>,
) -> Result<bool, Panicked> {
    guard(move || document.0.edit_style(index, bytes_in(fields)))
}

fn rearrange_styles(
    document: &mut DocumentCore,
    slots: Vec<ffi::StyleSlotIn>,
) -> Result<bool, Panicked> {
    guard(move || {
        let slots: Vec<StyleSlot> = slots
            .into_iter()
            .map(|s| StyleSlot {
                from: usize::try_from(s.from).ok(),
                fields: s.has_fields.then(|| bytes_in(s.fields)),
            })
            .collect();
        document.0.rearrange_styles(&slots)
    })
}

fn rearrange_script_info(
    document: &mut DocumentCore,
    slots: Vec<ffi::PropertySlotIn>,
) -> Result<bool, Panicked> {
    guard(move || {
        let slots: Vec<PropertySlot> = slots
            .into_iter()
            .map(|s| PropertySlot {
                from: usize::try_from(s.from).ok(),
                property: s.has_property.then_some((s.key, s.value)),
            })
            .collect();
        document.0.rearrange_script_info(&slots)
    })
}

fn add_attachment(
    document: &mut DocumentCore,
    graphic: bool,
    name: &[u8],
    bytes: &[u8],
) -> Result<bool, Panicked> {
    let kind = if graphic {
        AttachmentKind::Graphic
    } else {
        AttachmentKind::Font
    };
    guard(|| document.0.add_attachment(kind, name, bytes))
}

fn remove_attachment(document: &mut DocumentCore, index: usize) -> Result<bool, Panicked> {
    guard(|| document.0.remove_attachment(index))
}

#[allow(clippy::boxed_local)]
fn new_history(document: Box<DocumentCore>, name: &[u8]) -> Box<HistoryCore> {
    Box::new(HistoryCore(History::new(document.0, name.to_vec())))
}

fn history_document(history: &HistoryCore, step: usize) -> &DocumentCore {
    let document = &history
        .0
        .step(step)
        .unwrap_or_else(|| history.0.current())
        .document;
    DocumentCore::view(document)
}

fn history_document_mut(history: &mut HistoryCore) -> &mut DocumentCore {
    DocumentCore::view_mut(history.0.document_mut())
}

fn history_len(history: &HistoryCore) -> usize {
    history.0.len()
}

fn history_cursor(history: &HistoryCore) -> usize {
    history.0.cursor()
}

fn history_content(history: &HistoryCore, step: usize) -> u64 {
    history.0.step(step).map_or(0, |s| s.content)
}

fn history_index_of(history: &HistoryCore, content: u64) -> i64 {
    history.0.index_of(content).map_or(-1, |i| i as i64)
}

fn history_dropped(history: &HistoryCore) -> usize {
    history.0.dropped_steps()
}

fn selection_in(selection: ffi::SelectionData) -> StepSelection {
    let id = |value: u64| (value != 0).then_some(LineId(value));
    StepSelection {
        active: id(selection.active),
        selected: selection.selected.into_iter().map(LineId).collect(),
        anchor: id(selection.anchor),
        extent: id(selection.extent),
    }
}

fn selection_out(selection: &StepSelection) -> ffi::SelectionData {
    let id = |value: Option<LineId>| value.map_or(0, |id| id.0);
    ffi::SelectionData {
        active: id(selection.active),
        selected: selection.selected.iter().map(|id| id.0).collect(),
        anchor: id(selection.anchor),
        extent: id(selection.extent),
    }
}

#[allow(clippy::boxed_local)]
fn history_push(
    history: &mut HistoryCore,
    document: Box<DocumentCore>,
    name: &[u8],
    selection: ffi::SelectionData,
    amending: u64,
) -> Result<(), Panicked> {
    guard(move || {
        history.0.push(
            document.0,
            name.to_vec(),
            selection_in(selection),
            (amending != 0).then_some(amending),
        );
    })
}

fn jump_out(jump: Jump) -> ffi::JumpOut {
    match jump {
        Jump::Refused => ffi::JumpOut {
            kind: 0,
            selection: selection_out(&StepSelection::default()),
        },
        Jump::Stayed => ffi::JumpOut {
            kind: 1,
            selection: selection_out(&StepSelection::default()),
        },
        Jump::Moved(selection) => ffi::JumpOut {
            kind: 2,
            selection: selection_out(&selection),
        },
    }
}

fn history_undo(history: &mut HistoryCore) -> ffi::JumpOut {
    jump_out(history.0.undo().map_or(Jump::Refused, Jump::Moved))
}

fn history_redo(history: &mut HistoryCore) -> ffi::JumpOut {
    jump_out(history.0.redo().map_or(Jump::Refused, Jump::Moved))
}

fn history_go_to(history: &mut HistoryCore, step: usize) -> ffi::JumpOut {
    jump_out(history.0.go_to(step))
}

fn history_fold(
    history: &mut HistoryCore,
    base: u64,
    last: u64,
    name: &[u8],
) -> Result<bool, Panicked> {
    guard(|| history.0.fold_steps(base, last, name.to_vec()))
}

fn step_info(step: &hikari_subtitle::Step<CxxLine>) -> ffi::StepInfo {
    ffi::StepInfo {
        name: step.name.clone(),
        active: step.selection.active.map_or(0, |id| id.0),
        active_row: step.active_row,
        content: step.content,
        touched_lines: step.touched.lines,
        touched_row: step.touched.row,
    }
}

fn history_steps(history: &HistoryCore) -> Vec<ffi::StepInfo> {
    history.0.steps().map(step_info).collect()
}

fn history_step(history: &HistoryCore, step: usize) -> ffi::StepInfo {
    step_info(history.0.step(step).unwrap_or_else(|| history.0.current()))
}

impl DocumentCore {
    fn view(document: &Document<CxxLine>) -> &DocumentCore {
        // SAFETY: DocumentCore is a repr(transparent) wrapper of Document<CxxLine>, so the layouts match.
        unsafe { &*std::ptr::from_ref(document).cast::<DocumentCore>() }
    }

    fn view_mut(document: &mut Document<CxxLine>) -> &mut DocumentCore {
        // SAFETY: as in `view`; the exclusive borrow carries over unchanged.
        unsafe { &mut *std::ptr::from_mut(document).cast::<DocumentCore>() }
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
mod size_tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn bridge_record_sizes_stay_compact() {
        assert_eq!(size_of::<CxxLine>(), 48);
        assert_eq!(size_of::<Record<CxxLine>>(), 48);
        assert_eq!(size_of::<Section<CxxLine>>(), 96);
    }
}
