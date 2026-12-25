use hikari_subtitle::{
    Diagnostic, DiagnosticKind, DocumentParts, GroupMarker, Line, LineVisibility, Record,
    SectionKind, Severity, SourceSpan, SubtitleFormat, TextEncoding,
};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};

pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn goldens_dir() -> PathBuf {
    repository_root().join("tests/fixtures/document-goldens")
}

pub fn inputs() -> Vec<String> {
    let manifest = std::fs::read_to_string(goldens_dir().join("inputs.txt")).expect("inputs.txt");
    let inputs: Vec<String> = manifest
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert!(!inputs.is_empty(), "inputs.txt lists no inputs");
    inputs
}

pub struct Golden {
    entries: BTreeMap<String, Vec<u8>>,
}

impl Golden {
    pub fn read(input: &str, input_bytes: &[u8]) -> Self {
        let path = goldens_dir().join(format!("{}.golden", input.replace('/', "~")));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut entries = BTreeMap::new();
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let newline = rest
                .iter()
                .position(|&c| c == b'\n')
                .expect("a header line");
            let header = std::str::from_utf8(&rest[..newline]).expect("an ASCII header");
            rest = &rest[newline + 1..];
            let mut words = header
                .strip_prefix("== ")
                .expect("== <name> <length>")
                .split(' ');
            let name = words.next().expect("a name").to_owned();
            let size = words.next().expect("a length");
            if size == "input" {
                entries.insert(name, input_bytes.to_vec());
                continue;
            }
            let size: usize = size.parse().expect("a byte count");
            entries.insert(name, rest[..size].to_vec());
            rest = &rest[size + 1..];
        }
        Self { entries }
    }

    pub fn entry(&self, name: &str) -> &[u8] {
        self.entries
            .get(name)
            .unwrap_or_else(|| panic!("no {name} entry"))
    }
}

struct Dump {
    out: Vec<u8>,
    versions: BTreeMap<u64, u64>,
}

impl Dump {
    fn raw(&mut self, text: &str) {
        self.out.extend_from_slice(text.as_bytes());
    }

    fn quoted(&mut self, bytes: &[u8]) {
        self.out.push(b'"');
        for &c in bytes {
            if !(0x20..0x7f).contains(&c) || c == b'"' || c == b'\\' {
                let mut escaped = String::new();
                write!(escaped, "\\x{c:02x}").expect("writing to a String");
                self.raw(&escaped);
            } else {
                self.out.push(c);
            }
        }
        self.out.push(b'"');
    }

    fn field(&mut self, name: &str) {
        self.raw(&format!(" {name}="));
    }

    fn text(&mut self, name: &str, value: &[u8]) {
        self.field(name);
        self.quoted(value);
    }

    fn number(&mut self, name: &str, value: impl ToString) {
        self.field(name);
        self.raw(&value.to_string());
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.number(name, u8::from(value));
    }

    fn span(&mut self, name: &str, s: &SourceSpan) {
        self.field(name);
        self.raw(&format!(
            "{}+{}+{}",
            s.offset, s.length, s.terminator_length
        ));
    }

    fn list(&mut self, name: &str, values: &[Vec<u8>]) {
        self.field(name);
        self.out.push(b'[');
        for (i, value) in values.iter().enumerate() {
            if i > 0 {
                self.out.push(b',');
            }
            self.quoted(value);
        }
        self.out.push(b']');
    }

    fn numbered_in_order_of_appearance(&mut self, version: u64) -> u64 {
        if version == 0 {
            return 0;
        }
        let next = self.versions.len() as u64 + 1;
        *self.versions.entry(version).or_insert(next)
    }

    fn line(&mut self, l: &Line) {
        self.raw("  line");
        self.number("id", l.id.0);
        self.flag("comment", l.comment);
        self.flag("unparsed", l.unparsed);
        self.text("layer", &l.layer.lexeme);
        self.number("layer-value", l.layer.value);
        self.text("start", &l.start.lexeme);
        self.number("start-us", l.start.value.microseconds());
        self.text("end", &l.end.lexeme);
        self.number("end-us", l.end.value.microseconds());
        self.text("style", &l.style);
        self.text("actor", &l.actor);
        self.flag("bookmark", l.bookmark);
        self.field("visibility");
        self.raw(visibility_name(l.visibility));
        self.field("group");
        self.raw(marker_name(l.group));
        self.field("outer-groups");
        let outer: Vec<&str> = l.outer_groups().iter().map(|m| marker_name(*m)).collect();
        self.raw(&format!("[{}]", outer.join(",")));
        self.text("margin-l", &l.margin_left.lexeme);
        self.number("margin-l-value", l.margin_left.value);
        self.text("margin-r", &l.margin_right.lexeme);
        self.number("margin-r-value", l.margin_right.value);
        self.text("margin-v", &l.margin_vertical.lexeme);
        self.number("margin-v-value", l.margin_vertical.value);
        self.text("effect", &l.effect);
        self.text("text", &l.text);
        self.span("span", &l.span);
        self.flag("edited", l.edited);
        self.flag("inserted", l.inserted);
        if let Some(cue) = l.cue_number() {
            self.text("cue", cue);
        }
        if let Some(frame) = l.start_frame() {
            self.number("start-frame", frame);
        }
        if let Some(frame) = l.end_frame() {
            self.number("end-frame", frame);
        }
        if let Some(span) = l.original_span() {
            self.span("original-span", &span);
        }
        self.text("translation", l.translation());
        self.flag("unconfirmed", l.unconfirmed);
        let change = self.numbered_in_order_of_appearance(l.change_version);
        self.number("change", change);
        self.number("generated-from", l.generated_from().0);
        self.field("extradata-ids");
        let ids: Vec<String> = l.extradata_ids().iter().map(u32::to_string).collect();
        self.raw(&format!("[{}]", ids.join(",")));
        self.field("extra");
        self.out.push(b'[');
        for (i, e) in l.extra().iter().enumerate() {
            if i > 0 {
                self.out.push(b',');
            }
            self.quoted(&e.key);
            self.out.push(b':');
            self.quoted(&e.value);
        }
        self.raw("]\n");
    }

    fn record<L: Borrow<Line>>(&mut self, record: &Record<L>) {
        match record {
            Record::Line(l) => self.line(l.borrow()),
            Record::Style(r) => {
                self.raw("  style");
                self.text("name", &r.name);
                self.list("fields", &r.fields);
                self.span("span", &r.span);
                self.flag("inserted", r.inserted);
                self.flag("edited", r.edited);
                self.raw("\n");
            }
            Record::Property(r) => {
                self.raw("  property");
                self.text("key", &r.key);
                self.text("value", &r.value);
                self.span("span", &r.span);
                self.flag("edited", r.edited);
                self.flag("inserted", r.inserted);
                self.raw("\n");
            }
            Record::Format(r) => {
                self.raw("  format");
                self.list("fields", &r.fields);
                self.span("span", &r.span);
                self.raw("\n");
            }
            Record::Opaque(r) => {
                self.raw("  opaque");
                self.span("span", &r.span);
                if let Some(inserted) = &r.inserted {
                    self.text("inserted", inserted);
                }
                self.raw("\n");
            }
        }
    }
}

fn kind_name(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Preamble => "preamble",
        SectionKind::ScriptInfo => "script-info",
        SectionKind::Styles => "styles",
        SectionKind::SsaStyles => "ssa-styles",
        SectionKind::Events => "events",
        SectionKind::Fonts => "fonts",
        SectionKind::Graphics => "graphics",
        SectionKind::Unknown => "unknown",
        SectionKind::Hikari => "hikari",
        SectionKind::Cues => "cues",
        SectionKind::AegisubExtradata => "aegisub-extradata",
    }
}

fn marker_name(marker: GroupMarker) -> &'static str {
    match marker {
        GroupMarker::None => "none",
        GroupMarker::Description => "description",
        GroupMarker::Opened => "opened",
        GroupMarker::Closed => "closed",
    }
}

fn visibility_name(visibility: LineVisibility) -> &'static str {
    match visibility {
        LineVisibility::Visible => "visible",
        LineVisibility::Hidden => "hidden",
        LineVisibility::VisibleBlock => "visible-block",
    }
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "info",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

fn diagnostic_name(kind: DiagnosticKind) -> &'static str {
    match kind {
        DiagnosticKind::InvalidUtf8 => "invalid-utf8",
        DiagnosticKind::UnsupportedEncoding => "unsupported-encoding",
        DiagnosticKind::MalformedTime => "malformed-time",
        DiagnosticKind::MalformedEvent => "malformed-event",
        DiagnosticKind::MalformedPair => "malformed-pair",
        DiagnosticKind::RepeatedSection => "repeated-section",
        DiagnosticKind::UnknownSection => "unknown-section",
        DiagnosticKind::SsaStyles => "ssa-styles",
    }
}

fn format_name(format: SubtitleFormat) -> &'static str {
    match format {
        SubtitleFormat::Ass => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::TmPlayer => "tmplayer",
        SubtitleFormat::MicroDvd => "microdvd",
        SubtitleFormat::Mpl2 => "mpl2",
        SubtitleFormat::PlainText => "plain-text",
    }
}

/// The canonical dump that tests/core/document_dump.cpp writes.
pub fn dump<L: Borrow<Line> + Clone>(
    document: &DocumentParts<L>,
    diagnostics: &[Diagnostic],
) -> Vec<u8> {
    let mut d = Dump {
        out: Vec::new(),
        versions: BTreeMap::new(),
    };
    d.raw("document");
    d.field("format");
    d.raw(format_name(document.format));
    d.field("encoding");
    d.raw(if document.encoding == TextEncoding::Utf8WithBom {
        "utf8-bom"
    } else {
        "utf8"
    });
    d.number("source-bytes", document.source.len());
    d.raw("\n");
    for entry in &document.extradata {
        d.raw("extradata");
        d.number("id", entry.id);
        d.text("key", &entry.data.key);
        d.text("value", &entry.data.value);
        d.raw("\n");
    }
    for section in &document.sections {
        d.raw("section");
        d.field("kind");
        d.raw(kind_name(section.kind));
        d.text("header", &section.header);
        if let Some(span) = &section.header_span {
            d.span("header-span", span);
        }
        d.raw("\n");
        for record in section.records.iter() {
            d.record(record);
        }
    }
    for diagnostic in diagnostics {
        d.raw("diagnostic");
        d.field("severity");
        d.raw(severity_name(diagnostic.severity));
        d.field("kind");
        d.raw(diagnostic_name(diagnostic.kind));
        d.number("offset", diagnostic.byte_offset);
        d.text("excerpt", &diagnostic.excerpt);
        d.raw("\n");
    }
    d.out
}
