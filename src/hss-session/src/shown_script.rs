use crate::binding::HssBinding;
use crate::generated::{Composer, GeneratedView};
use crate::rows::GeneratedLines;
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::HssId;
use hikari_subtitle::{Chunked, DocumentParts, Record, Section, SectionKind, Sections, SharedLine};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

type LineRecord = Record<SharedLine>;
type Parts = DocumentParts<SharedLine>;

/// The script of an open `.hss` for the video renderer. It keeps what it wrote, so an edit writes
/// only the Lines around it again.
#[derive(Default)]
pub struct ShownScript {
    setup: Option<Setup>,
    written: HashMap<usize, Written>,
}

#[derive(PartialEq)]
struct Setup {
    lines: Arc<GeneratedLines>,
    before_own: Arc<BTreeMap<HssId, usize>>,
    unseen: BTreeSet<HssId>,
    options: SaveOptions,
    script_info: Vec<LineRecord>,
}

struct Written {
    chunk: Arc<Vec<LineRecord>>,
    before: Option<HssId>,
    after: Option<HssId>,
    script: Vec<u8>,
}

impl ShownScript {
    /// `document` with the generated Lines of `view`, except those of the `unseen` sources.
    pub fn write(
        &mut self,
        document: &SubtitleDocument,
        view: Option<&GeneratedView>,
        unseen: &BTreeSet<HssId>,
        options: SaveOptions,
    ) -> Vec<u8> {
        let nothing = GeneratedView::default();
        let parts = document.parts();
        let mut events = parts.sections.iter().enumerate();
        let events = events.find(|(_, section)| section.kind == SectionKind::Events);
        let (Some(binding), Some((at, events))) = (HssBinding::of(document), events) else {
            return encode_ass(parts, options);
        };
        let composer = Composer {
            binding,
            view: view.unwrap_or(&nothing),
            unseen,
        };
        let info = parts.sections.iter();
        let info = info.filter(|section| section.kind == SectionKind::ScriptInfo);
        let setup = Setup {
            lines: Arc::clone(&composer.view.lines),
            before_own: Arc::clone(&composer.view.before_own),
            unseen: unseen.clone(),
            options,
            script_info: info.flat_map(|s| s.records.iter().cloned()).collect(),
        };
        if self.setup.as_ref() != Some(&setup) {
            self.written.clear();
        }

        let mut around = parts.clone();
        composer.add_styles(&mut around);
        let without_lines: Vec<_> = events
            .records
            .iter()
            .take_while(|record| !matches!(record, Record::Line(_)))
            .cloned()
            .collect();
        around.sections.update_records(at, |records| {
            *records = Chunked::from(without_lines);
            1
        });
        let all = encode_ass(&around, options);
        let mut head = around.clone();
        head.sections = Sections::from(
            around
                .sections
                .iter()
                .take(at + 1)
                .cloned()
                .collect::<Vec<_>>(),
        );
        let head = encode_to_continue(&head, options);
        let tail = all.get(head.len()..).unwrap_or_default();

        let one_chunk = OneChunk::new(parts, setup.script_info.clone(), options);
        let chunks = events.records.chunks();
        let mut written = HashMap::with_capacity(chunks.len());
        let mut script = head.clone();
        for (nth, chunk) in chunks.iter().enumerate() {
            let before = nth.checked_sub(1).and_then(|nth| chunks[nth].last());
            let before = composer.source_of(before);
            let after = chunks.get(nth + 1).and_then(|chunk| chunk.first());
            let after = composer.source_of(after);
            let key = Arc::as_ptr(chunk).addr();
            let known = self.written.remove(&key).filter(|known| {
                Arc::ptr_eq(&known.chunk, chunk) && known.before == before && known.after == after
            });
            let known = known.unwrap_or_else(|| {
                let lines: Vec<_> = chunk
                    .iter()
                    .filter(|record| matches!(record, Record::Line(_)))
                    .collect();
                let mut next = parts.next_line_id;
                let shown = composer.shown(&lines, before.as_ref(), after.as_ref(), &mut next);
                Written {
                    chunk: Arc::clone(chunk),
                    before,
                    after,
                    script: one_chunk.write(shown),
                }
            });
            script.extend_from_slice(&known.script);
            written.insert(key, known);
        }
        script.extend_from_slice(tail);
        self.written = written;
        self.setup = Some(setup);
        script
    }
}

/// `parts` without the empty line that ends its last section, so that more Lines can follow.
fn encode_to_continue(parts: &Parts, options: SaveOptions) -> Vec<u8> {
    let mut script = encode_ass(parts, options);
    if script.ends_with(b"\n\n") {
        script.pop();
    }
    script
}

/// Writes some Lines as [`encode_ass`] does in a whole file.
struct OneChunk {
    parts: Parts,
    head: usize,
    options: SaveOptions,
}

impl OneChunk {
    fn new(of: &Parts, script_info: Vec<LineRecord>, options: SaveOptions) -> Self {
        let section = |kind, header: &[u8], records: Vec<LineRecord>| Section {
            kind,
            header: header.to_vec(),
            header_span: None,
            records: Chunked::from(records),
        };
        let parts = Parts {
            source: Arc::clone(&of.source),
            encoding: of.encoding,
            format: of.format,
            sections: Sections::from(vec![
                section(SectionKind::ScriptInfo, b"[Script Info]", script_info),
                section(SectionKind::Events, b"[Events]", Vec::new()),
            ]),
            extradata: Vec::new(),
            next_line_id: of.next_line_id,
            frame_rate: None,
            native: None,
        };
        let mut head = encode_ass(&parts, options);
        drop_last_newline(&mut head);
        Self {
            head: encode_to_continue(&parts, options).len(),
            parts,
            options,
        }
    }

    fn write(&self, lines: Vec<LineRecord>) -> Vec<u8> {
        let mut parts = self.parts.clone();
        parts.sections.update_records(1, |records| {
            *records = Chunked::from(lines);
            records.len()
        });
        encode_to_continue(&parts, self.options).split_off(self.head)
    }
}

fn drop_last_newline(script: &mut Vec<u8>) {
    let newline = if script.ends_with(b"\r\n") { 2 } else { 1 };
    script.truncate(script.len().saturating_sub(newline));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SourceState, open_hss, with_generated_lines};
    use hikari_hss::GeneratedAssLine;
    use std::fmt::Write as _;

    fn made(text: &str) -> GeneratedAssLine {
        GeneratedAssLine {
            comment: false,
            layer: 3,
            start: hikari_subtitle::DocumentTime::from_microseconds(1_000_000),
            end: hikari_subtitle::DocumentTime::from_microseconds(2_000_000),
            style: "Sign".to_owned(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: String::new(),
            text: text.to_owned(),
            extradata: Vec::new(),
            place: None,
        }
    }

    #[test]
    fn a_kept_script_is_the_one_a_whole_encode_writes_after_every_edit() {
        let options = SaveOptions {
            renderer: true,
            ..SaveOptions::default()
        };
        let id = |n: u32| {
            let letters = b"abcdefghijklmnop";
            let digits = (0..8).map(|at| letters[(n >> (4 * at)) as usize & 15] as char);
            HssId::parse(&digits.collect::<String>()).expect("an id")
        };
        let mut text = "HikariSub Source 1\n\n[style Sign]\nfont: 50 Arial\n".to_owned();
        for n in 0..700 {
            write!(
                text,
                "\n@{} 0:01.000 0:02.000\nstyle: Sign\n> line {n}\n",
                id(n)
            )
            .unwrap();
        }
        let mut document = SubtitleDocument::new(open_hss(text.as_bytes(), None).document);
        let mut view = GeneratedView::default();
        let sources = [0, 255, 256, 257, 511, 699];
        view.lines = Arc::new(sources.map(|n| (id(n), vec![made("a"), made("b")])).into());
        view.before_own = Arc::new([(id(256), 1), (id(699), 2)].into());
        view.sources = Arc::new(sources.map(|n| (id(n), SourceState::Ready)).into());

        let mut script = ShownScript::default();
        let mut check = |document: &SubtitleDocument, view: &GeneratedView, unseen: &[u32]| {
            let unseen = unseen.iter().map(|n| id(*n)).collect();
            let whole = with_generated_lines(document, view, &unseen);
            let whole = encode_ass(whole.parts(), options);
            let kept = script.write(document, Some(view), &unseen, options);
            assert_eq!(
                String::from_utf8_lossy(&kept),
                String::from_utf8_lossy(&whole)
            );
            whole
        };
        let first = check(&document, &view, &[]);
        assert_eq!(first, check(&document, &view, &[]));

        let lines: Vec<_> = document.lines().map(|line| line.id).collect();
        document.remove_lines_if(|line| line.id == lines[256] || line.id == lines[300]);
        assert_ne!(first, check(&document, &view, &[]));

        Arc::make_mut(&mut view.lines).insert(id(400), vec![made("new")]);
        check(&document, &view, &[]);
        let hidden = check(&document, &view, &[0, 400]);
        assert!(!String::from_utf8_lossy(&hidden).contains("new"));
    }
}
