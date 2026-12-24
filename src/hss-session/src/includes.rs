use crate::binding::{
    HssBinding, IncludeProblem, IncludeSource, document_info, document_styles, resolve,
};
use crate::project::{
    IncludedContent, Origin, OriginKind, effective_styles, info_pairs, project, style_records,
};
use crate::reconcile::same_locked_line;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssDocument, HssId, IncludeSpec};
use hikari_subtitle::{Arranged, Line, LineId, NativeSource, SharedLine, StyleRecord, StyleSlot};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Other `include:` entries for a `.hss` Document, with what they lead to.
#[derive(Debug, Clone)]
pub struct ChangedIncludes {
    includes: Vec<IncludeSpec>,
    included: Option<IncludedContent>,
    problems: Vec<IncludeProblem>,
}

impl ChangedIncludes {
    /// Reads what the entries of `document` lead to once `change` has changed them. `None` when it isn't an editable `.hss`.
    pub fn read(
        document: &SubtitleDocument,
        change: impl FnOnce(&mut Vec<IncludeSpec>),
        source: &IncludeSource<'_>,
    ) -> Option<Self> {
        let binding = HssBinding::of(document).filter(|it| !it.hss.is_read_only())?;
        let mut hss = HssDocument::clone(&binding.hss);
        change(&mut hss.header.includes);
        let (included, problems) = resolve(&hss, Some(source));
        Some(Self {
            includes: hss.header.includes,
            included,
            problems,
        })
    }

    pub fn problems(&self) -> &[IncludeProblem] {
        &self.problems
    }

    /// Whether the included entries, their contents or their problems differ from what `document` holds.
    pub fn differs(&self, document: &SubtitleDocument) -> bool {
        let Some(binding) = HssBinding::of(document) else {
            return false;
        };
        binding.hss.header.includes != self.includes
            || binding.included.as_deref() != self.included.as_ref()
            || binding.include_problems() != self.problems
    }

    /// Gives `document` these entries with their Lines and styles, and keeps every other edit. Run it in a Command, so
    /// that undo brings the earlier ones back. `false`, with nothing changed, when it can't be done.
    pub fn apply(self, document: &mut SubtitleDocument) -> bool {
        let Some(before) = HssBinding::of(document).cloned() else {
            return false;
        };
        let mut hss = HssDocument::clone(&before.hss);
        if hss.header.includes != self.includes {
            hss.header.includes = self.includes;
            hss.header.meta.edited = true;
        }

        let mut working = document.clone();
        let Some(origins) = arrange_lines(&mut working, &before, &hss, self.included.as_ref())
        else {
            return false;
        };
        let old_styles = effective_styles(&before.hss, before.included.as_deref());
        let new_styles = effective_styles(&hss, self.included.as_ref());
        if !working.rearrange_styles(&style_slots(
            &working,
            &style_records(&old_styles),
            &style_records(&new_styles),
        )) {
            return false;
        }
        let known: HashSet<Vec<u8>> = document_info(&working)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let had = info_pairs(&before.hss, &old_styles);
        for pair in info_pairs(&hss, &new_styles) {
            if !had.contains(&pair) && !known.contains(&pair.0) {
                working.set_script_info(&pair.0, pair.1);
            }
        }
        let changed = before.with_includes(hss, self.included, origins, self.problems);
        working.set_native(Some(NativeSource::new(changed)));
        *document = working;
        true
    }
}

/// The styles `wanted` shows, each as `document` has it now, without the ones it removed, then its own new ones.
fn style_slots(
    document: &SubtitleDocument,
    before: &[StyleRecord],
    wanted: &[StyleRecord],
) -> Vec<StyleSlot> {
    let shown = document_styles(document);
    let mut left: Vec<usize> = (0..shown.len()).collect();
    let mut slots = Vec::new();
    let had = |name: &[u8]| before.iter().find(|style| style.name == name);
    for style in wanted {
        let at = left.iter().position(|&at| shown[at].name == style.name);
        if let Some(at) = at {
            let index = left.remove(at);
            let unchanged = had(&style.name).is_some_and(|old| old.fields == shown[index].fields);
            if unchanged && style.fields != shown[index].fields {
                slots.push(StyleSlot {
                    from: None,
                    fields: Some(style.fields.clone()),
                });
            } else {
                slots.push(StyleSlot {
                    from: Some(index),
                    fields: None,
                });
            }
        } else if had(&style.name).is_none() {
            slots.push(StyleSlot {
                from: None,
                fields: Some(style.fields.clone()),
            });
        }
    }
    let is_gone =
        |at: &usize| had(&shown[*at].name).is_some_and(|old| old.fields == shown[*at].fields);
    let own = left.into_iter().filter(|at| !is_gone(at));
    slots.extend(own.map(|at| StyleSlot {
        from: Some(at),
        fields: None,
    }));
    slots
}

/// Puts the Lines of `included` before the Document's own, and gives where every Line then comes from.
fn arrange_lines(
    document: &mut SubtitleDocument,
    before: &HssBinding,
    hss: &HssDocument,
    included: Option<&IncludedContent>,
) -> Option<HashMap<LineId, Origin>> {
    let projection = project(hss, included);
    let is_included = |origin: &Origin| matches!(origin.kind, OriginKind::Included { .. });
    let shown = SubtitleDocument::new(projection.parts);
    let wanted: Vec<(&Line, &Origin)> = shown
        .lines()
        .filter_map(|line| Some((&**line, projection.origins.get(&line.id)?)))
        .filter(|(_, origin)| is_included(origin))
        .collect();

    let mut had: HashMap<&HssId, Vec<LineId>> = HashMap::new();
    let mut own = Vec::new();
    for line in document.lines() {
        match before.origin(line.id).filter(|it| is_included(it)) {
            Some(origin) => had.entry(&origin.id).or_default().push(line.id),
            None => own.push(Arranged::Keep(line.id)),
        }
    }
    let mut order: Vec<Arranged<SharedLine>> = Vec::new();
    for (line, origin) in &wanted {
        let is_as_shown = |held: &LineId| {
            let held = document.line(*held);
            held.is_some_and(|held| same_locked_line(held, line))
        };
        let kept = had
            .get_mut(&origin.id)
            .filter(|lines| lines.first().is_some_and(is_as_shown));
        order.push(match kept {
            Some(lines) => Arranged::Keep(lines.remove(0)),
            None => Arranged::New(SharedLine::new((*line).clone())),
        });
    }
    let gone: HashSet<LineId> = had.into_values().flatten().collect();
    order.extend(own);
    document.remove_lines_if(|line| gone.contains(&line.id));
    if !document.arrange_lines(order) {
        return None;
    }

    let mut origins = before.opened_origins().clone();
    origins.retain(|_, origin| !is_included(origin));
    for (line, (as_read, origin)) in document.lines().zip(&wanted) {
        let as_read = Line {
            id: line.id,
            ..(*as_read).clone()
        };
        origins.insert(
            line.id,
            Origin {
                shown: Arc::new(as_read),
                ..(*origin).clone()
            },
        );
    }
    Some(origins)
}
