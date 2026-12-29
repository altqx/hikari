use crate::binding::HssBinding;
use crate::generated::{Composer, GeneratedView, Piece, push_generated};
use crate::rows::GeneratedLines;
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::HssId;
use hikari_subtitle::{
    Chunked, DocumentParts, LineId, Record, Section, SectionKind, Sections, SharedLine,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

type LineRecord = Record<SharedLine>;
type Parts = DocumentParts<SharedLine>;

/// The script of an open `.hss` for the video renderer. It keeps what it wrote, so an edit writes
/// only the Lines around it again.
#[derive(Default)]
pub struct ShownScript {
    setup: Option<Setup>,
    written: HashMap<usize, Written>,
    made: HashMap<HssId, [Vec<u8>; 2]>,
    lines: Arc<GeneratedLines>,
    before_own: Arc<BTreeMap<HssId, usize>>,
}

#[derive(PartialEq)]
struct Setup {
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
            unseen: unseen.clone(),
            options,
            script_info: info.flat_map(|s| s.records.iter().cloned()).collect(),
        };
        if self.setup.as_ref() != Some(&setup) {
            self.written.clear();
            self.made.clear();
        }
        self.forget_changed(&composer);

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
                let pieces = composer.pieces(&lines, before.as_ref(), after.as_ref());
                let script = one_chunk.write_pieces(pieces, &mut self.made);
                Written {
                    chunk: Arc::clone(chunk),
                    before,
                    after,
                    script,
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

    /// Forgets what was written for the sources whose generated Lines are others now.
    fn forget_changed(&mut self, composer: &Composer<'_>) {
        let view = composer.view;
        let is_same = Arc::ptr_eq(&self.lines, &view.lines)
            && Arc::ptr_eq(&self.before_own, &view.before_own);
        if is_same {
            return;
        }
        let ids: BTreeSet<&HssId> = self.lines.keys().chain(view.lines.keys()).collect();
        let changed: HashSet<&HssId> = ids
            .into_iter()
            .filter(|id| {
                self.lines.get(id) != view.lines.get(id)
                    || self.before_own.get(id) != view.before_own.get(id)
            })
            .collect();
        if !changed.is_empty() {
            self.made.retain(|id, _| !changed.contains(id));
            self.written.retain(|_, written| {
                let sources = written.chunk.iter();
                let mut sources = sources.filter_map(|record| composer.source_of(Some(record)));
                !sources.any(|source| changed.contains(&source))
            });
        }
        self.lines = Arc::clone(&view.lines);
        self.before_own = Arc::clone(&view.before_own);
    }
}

/// `parts` without the empty line that ends its last section, so that more Lines can follow.
fn encode_to_continue(parts: &Parts, options: SaveOptions) -> Vec<u8> {
    let mut script = encode_ass(parts, options);
    for newline in ["\n", "\r\n"] {
        if script.ends_with(newline.repeat(2).as_bytes()) {
            script.truncate(script.len() - newline.len());
        }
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
        Self {
            head: encode_to_continue(&parts, options).len(),
            parts,
            options,
        }
    }

    fn write_pieces(
        &self,
        pieces: Vec<Piece<'_>>,
        made: &mut HashMap<HssId, [Vec<u8>; 2]>,
    ) -> Vec<u8> {
        let mut script = Vec::new();
        let mut own = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Own(record) => own.push(record.into_owned()),
                Piece::Made(source, side, lines, _) => {
                    if !own.is_empty() {
                        script.extend(self.write(std::mem::take(&mut own)));
                    }
                    let written = made.entry(source.clone()).or_default();
                    let written = &mut written[side as usize];
                    if written.is_empty() {
                        let mut records = Vec::with_capacity(lines.len());
                        let mut next = self.parts.next_line_id;
                        push_generated(&mut records, lines, |_| LineId(0), &mut next);
                        *written = self.write(records);
                    }
                    script.extend_from_slice(written);
                }
            }
        }
        if !own.is_empty() {
            script.extend(self.write(own));
        }
        script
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SourceState, convert_to_hss, open_hss, with_generated_lines};
    use hikari_hss::GeneratedAssLine;
    use std::fmt::Write as _;
    use std::path::Path;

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
    fn a_converted_file_with_windows_line_ends_keeps_every_line() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
            Format: Name, Fontname, Fontsize\nStyle: Sign,Arial,50\n\n[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,one\n\
            Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,two\n"
            .replace('\n', "\r\n");
        let mut document = SubtitleDocument::new(hikari_ass::load_ass(ass.as_bytes()).document);
        let conversion = convert_to_hss(&document, Path::new("song.ass")).unwrap();
        document.set_native(Some(conversion.native));
        let second = document.lines().nth(1).unwrap().id;
        let source = HssBinding::of(&document).unwrap().id_for(second).unwrap();
        let view = GeneratedView {
            lines: Arc::new([(source.clone(), vec![made("a"), made("b")])].into()),
            before_own: Arc::new([(source.clone(), 1)].into()),
            sources: Arc::new([(source, SourceState::Ready)].into()),
            ..GeneratedView::default()
        };
        let options = SaveOptions {
            renderer: true,
            ..SaveOptions::default()
        };
        let whole = with_generated_lines(&document, &view, &BTreeSet::new());
        let whole = encode_ass(whole.parts(), options);
        let shown = ShownScript::default().write(&document, Some(&view), &BTreeSet::new(), options);
        assert_eq!(
            String::from_utf8_lossy(&shown),
            String::from_utf8_lossy(&whole)
        );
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
        Arc::make_mut(&mut view.lines).insert(id(256), vec![made("c")]);
        Arc::make_mut(&mut view.before_own).remove(&id(699));
        Arc::make_mut(&mut view.lines).remove(&id(511));
        check(&document, &view, &[]);
        let hidden = check(&document, &view, &[0, 400]);
        assert!(!String::from_utf8_lossy(&hidden).contains("new"));
    }
}
