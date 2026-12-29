use crate::HssBinding;
use crate::generated::{Composer, GeneratedView, push_generated};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;
use hikari_hss::{GeneratedAssLine, HssId};
use hikari_subtitle::{Chunked, DocumentParts, LineId, Record, SectionKind, SharedLine};
use std::collections::BTreeSet;

/// A generated Line of a source, counted from 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedLineAt {
    pub source: HssId,
    pub index: usize,
}

/// The generated Lines in the picture at one time, to find the one under the pointer.
pub struct ShownGeneratedLines {
    without_lines: DocumentParts<SharedLine>,
    bottom_to_top: Vec<(GeneratedLineAt, GeneratedAssLine)>,
}

impl ShownGeneratedLines {
    pub fn new(
        document: &SubtitleDocument,
        view: &GeneratedView,
        unseen: &BTreeSet<HssId>,
        time_ms: i64,
    ) -> Option<Self> {
        let binding = HssBinding::of(document)?;
        let time = time_ms * 1000;
        let is_shown = |line: &GeneratedAssLine| {
            !line.comment && (line.start.microseconds()..line.end.microseconds()).contains(&time)
        };
        let mut seen = BTreeSet::new();
        let mut lines = Vec::new();
        for source in document.lines().filter_map(|line| binding.hss_id(line.id)) {
            let made = view
                .lines
                .get(&source)
                .filter(|_| !unseen.contains(&source));
            let Some(made) = made.filter(|_| seen.insert(source.clone())) else {
                continue;
            };
            let shown = made.iter().enumerate().filter(|(_, line)| is_shown(line));
            lines.extend(shown.map(|(index, line)| {
                let source = source.clone();
                (GeneratedLineAt { source, index }, line.clone())
            }));
        }
        lines.sort_by_key(|(_, line)| line.layer);

        let mut without_lines = document.parts().clone();
        let composer = Composer {
            binding,
            view,
            unseen,
        };
        composer.add_styles(&mut without_lines);
        for section in 0..without_lines.sections.len() {
            if without_lines.sections[section].kind == SectionKind::Events {
                without_lines.sections.update_records(section, |records| {
                    records.retain(|record| !matches!(record, Record::Line(_)))
                });
            }
        }
        (!lines.is_empty()).then_some(Self {
            without_lines,
            bottom_to_top: lines,
        })
    }

    /// The topmost Line under the pointer. `is_hit` draws a script and looks at the place.
    pub fn topmost<E>(
        &self,
        options: SaveOptions,
        mut is_hit: impl FnMut(Vec<u8>) -> Result<bool, E>,
    ) -> Result<Option<GeneratedLineAt>, E> {
        let mut from = 0;
        let mut to = self.bottom_to_top.len();
        if !is_hit(self.script(from, to, options))? {
            return Ok(None);
        }
        while to - from > 1 {
            let middle = from + (to - from) / 2;
            if is_hit(self.script(middle, to, options))? {
                from = middle;
            } else {
                to = middle;
            }
        }
        Ok(self.bottom_to_top.get(from).map(|(at, _)| at.clone()))
    }

    fn script(&self, from: usize, to: usize, options: SaveOptions) -> Vec<u8> {
        let mut parts = self.without_lines.clone();
        let mut next = parts.next_line_id;
        let mut lines = Vec::new();
        for (_, line) in &self.bottom_to_top[from..to] {
            push_generated(
                &mut lines,
                std::slice::from_ref(line),
                |_| LineId(0),
                &mut next,
            );
        }
        let mut sections = parts.sections.iter();
        if let Some(events) = sections.position(|s| s.kind == SectionKind::Events) {
            parts.sections.update_records(events, |records| {
                let shown = records.iter().cloned().chain(lines);
                *records = Chunked::from(shown.collect::<Vec<_>>());
                records.len()
            });
        }
        encode_ass(&parts, options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open_hss;
    use hikari_subtitle::DocumentTime;
    use std::convert::Infallible;
    use std::sync::Arc;

    #[test]
    fn the_topmost_line_at_the_place_is_found_with_few_drawings() {
        let file = "HikariSub Source 1\n\n[style Sign]\nfont: 50 Arial\n\n\
            @aaaaaaaa 0:01.000 0:09.000\nstyle: Sign\n> one\n\n\
            @bbbbbbbb 0:01.000 0:09.000\nstyle: Sign\n> two\n";
        let document = SubtitleDocument::new(open_hss(file.as_bytes(), None).document);
        let made = |source: &str, count: usize, start_ms: i64| {
            let line = |nth: usize| GeneratedAssLine {
                comment: false,
                layer: nth as i64 % 7,
                start: DocumentTime::from_microseconds(start_ms * 1000),
                end: DocumentTime::from_microseconds(9_000_000),
                style: "Sign".to_owned(),
                actor: String::new(),
                margin_left: 0,
                margin_right: 0,
                margin_vertical: 0,
                effect: String::new(),
                text: format!("<{source} {nth}>"),
                extradata: Vec::new(),
                place: None,
            };
            let id = HssId::parse(source).unwrap();
            (id, (0..count).map(line).collect::<Vec<_>>())
        };
        let lines = [made("aaaaaaaa", 500, 1000), made("bbbbbbbb", 500, 5000)];
        let view = GeneratedView {
            lines: Arc::new(lines.into()),
            ..GeneratedView::default()
        };
        let find = |time_ms, unseen: &BTreeSet<HssId>, under: &[&str]| {
            let shown = ShownGeneratedLines::new(&document, &view, unseen, time_ms)?;
            let mut drawn = 0;
            let found = shown.topmost(SaveOptions::default(), |script| {
                drawn += 1;
                let script = String::from_utf8_lossy(&script);
                Ok::<_, Infallible>(under.iter().any(|text| script.contains(text)))
            });
            assert!(drawn <= 12, "{drawn} drawings");
            let Ok(found) = found;
            found.map(|at| (at.source.to_string(), at.index))
        };
        let nothing = BTreeSet::new();
        let both = ["<aaaaaaaa 13>", "<bbbbbbbb 12>", "<aaaaaaaa 0>"];
        assert_eq!(
            find(6000, &nothing, &both),
            Some(("aaaaaaaa".to_owned(), 13)),
            "the higher layer"
        );
        let same_layer = ["<aaaaaaaa 12>", "<bbbbbbbb 5>"];
        assert_eq!(
            find(6000, &nothing, &same_layer),
            Some(("bbbbbbbb".to_owned(), 5)),
            "the later source"
        );
        assert_eq!(
            find(2000, &nothing, &same_layer),
            Some(("aaaaaaaa".to_owned(), 12)),
            "the other isn't shown yet"
        );
        let hidden = BTreeSet::from([HssId::parse("bbbbbbbb").unwrap()]);
        assert_eq!(
            find(6000, &hidden, &same_layer),
            Some(("aaaaaaaa".to_owned(), 12))
        );
        assert_eq!(find(6000, &nothing, &["elsewhere"]), None);
    }
}
