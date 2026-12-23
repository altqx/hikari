use hikari_document::SubtitleDocument;
use hikari_hss::HssId;
use hikari_hss_session::HssBinding;
use hikari_subtitle::{DocumentParts, Line, LineId, Record, SharedLine};
use std::collections::HashMap;

/// Gives the Lines of `ass` the ids of the Lines of `document` they come from, by the block in `sources`,
/// and the others new ids. Returns the Lines that each Line of `document` became.
pub(crate) fn take_ids(
    ass: &mut DocumentParts<SharedLine>,
    sources: &[HssId],
    document: &SubtitleDocument,
) -> HashMap<LineId, Vec<LineId>> {
    let Some(binding) = HssBinding::of(document) else {
        return HashMap::new();
    };
    let mut shown: HashMap<HssId, Vec<LineId>> = HashMap::new();
    for line in document.lines() {
        if let Some(block) = binding.hss_id(line.id) {
            shown.entry(block).or_default().push(line.id);
        }
    }
    let mut made: HashMap<&HssId, Vec<usize>> = HashMap::new();
    for (at, block) in sources.iter().enumerate() {
        made.entry(block).or_default().push(at);
    }

    let mut ids: Vec<Option<LineId>> = vec![None; sources.len()];
    for (block, places) in &made {
        for (&at, &line) in places.iter().zip(shown.get(block).into_iter().flatten()) {
            ids[at] = Some(line);
        }
    }
    let mut next = document.parts().next_line_id;
    let mut new_id = || {
        next += 1;
        LineId(next - 1)
    };
    let ids: Vec<LineId> = ids
        .into_iter()
        .map(|id| id.unwrap_or_else(&mut new_id))
        .collect();

    let mut lines = HashMap::new();
    for (block, places) in made {
        let shown = shown.get(block).map_or(&[][..], Vec::as_slice);
        let one_each = shown.len() == places.len();
        for (nth, &line) in shown.iter().enumerate() {
            let places = if one_each {
                &places[nth..=nth]
            } else {
                &places
            };
            lines.insert(line, places.iter().map(|&at| ids[at]).collect());
        }
    }

    let mut ids = ids.into_iter();
    for section in 0..ass.sections.len() {
        ass.sections.update_records(section, |records| {
            records.update(|record| match record {
                Record::Line(line) => Some(Record::Line(SharedLine::new(Line {
                    id: ids.next().unwrap_or_else(&mut new_id),
                    ..Line::clone(line)
                }))),
                _ => None,
            })
        });
    }
    ass.next_line_id = next;
    lines
}
