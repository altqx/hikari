use std::collections::HashSet;
use std::rc::Rc;

use gpui::{App, Global};
use hikari_document::{DocumentId, LineId};

/// Lines of one document that the Find panel's search matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHits {
    pub document: DocumentId,
    pub lines: HashSet<LineId>,
}

/// The current search's matches; observe it with `cx.observe_global::<SearchHitsGlobal>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHitsGlobal(pub Option<Rc<SearchHits>>);

impl Global for SearchHitsGlobal {}

/// Publishes the lines the search matches; `None` when nothing is searched for.
pub fn set_search_hits(hits: Option<SearchHits>, cx: &mut App) {
    let hits = SearchHitsGlobal(hits.map(Rc::new));
    if *cx.default_global::<SearchHitsGlobal>() != hits {
        cx.set_global(hits);
    }
}
