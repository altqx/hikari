use hikari_subtitle::{
    Document, LinePayload, Record, SectionKind, StyleRecord, StyleValues, decode_style,
};

fn decode_style_record(record: &StyleRecord, ssa: bool) -> StyleValues {
    let fields = record.fields.join(&b',');
    let line = [b"Style: ".as_slice(), fields.trim_ascii_start()].concat();
    decode_style(&line, ssa)
}

/// Decodes every style record in `document` in document order.
pub fn decode_styles<L: LinePayload>(document: &Document<L>) -> Vec<StyleValues> {
    let mut out = Vec::new();
    let mut ssa = false;
    for section in document.parts().sections.iter() {
        if section.kind == SectionKind::SsaStyles {
            ssa = true;
        }
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                out.push(decode_style_record(style.as_ref(), ssa));
            }
        }
    }
    out
}
