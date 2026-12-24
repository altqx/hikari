use crate::id::HssId;
use crate::import::has_karaoke_tags;
use crate::model::{GraphBlock, HssBlock, HssDocument, LineBlock};
use serde_json::Value;
use std::collections::HashSet;

/// Which sources a graph runs on, as its style and its settings say.
#[derive(Debug, Clone)]
pub struct GraphScope {
    style: Option<String>,
    targets_lines: bool,
    /// The chosen Lines of a `lines` graph, the left out ones of a karaoke graph. `None` is a Line named without
    /// its id, as an imported graph names it.
    named: Vec<Option<HssId>>,
}

impl GraphBlock {
    pub fn scope(&self) -> GraphScope {
        let settings: Value = serde_json::from_str(&self.body.join("\n")).unwrap_or_default();
        let targets_lines = settings["target"] == "lines";
        let named = if targets_lines { "sources" } else { "skip" };
        let named = settings[named].as_array().into_iter().flatten();
        GraphScope {
            style: (settings["allStyles"] != true)
                .then(|| self.style.clone())
                .flatten(),
            targets_lines,
            named: named
                .map(|line| HssId::parse(line["id"].as_str()?).ok())
                .collect(),
        }
    }
}

/// An ASS, and a Document that shows a `.hss`, have `;` for a comma in a style's name.
pub(crate) fn is_same_style(a: &str, b: &str) -> bool {
    let shown = |name: &str| name.replace(',', ";");
    a == b || shown(a) == shown(b)
}

impl HssDocument {
    /// The Lines that the file's graphs with `target: lines` name by their ids.
    pub fn lines_chosen_by_graphs(&self) -> HashSet<HssId> {
        let scopes = self.blocks.iter().filter_map(|block| match block {
            HssBlock::Graph(graph) => Some(graph.scope()),
            _ => None,
        });
        scopes.flat_map(GraphScope::into_chosen).collect()
    }
}

impl GraphScope {
    pub(crate) fn into_chosen(self) -> impl Iterator<Item = HssId> {
        let is_chosen = self.targets_lines;
        self.named.into_iter().flatten().filter(move |_| is_chosen)
    }

    pub(crate) fn takes_style(&self, style: &str) -> bool {
        let own = self.style.as_deref();
        self.targets_lines || own.is_none_or(|own| is_same_style(own, style))
    }

    /// Whether the graph may make Lines from `source`. A comment makes none.
    pub fn runs_on(&self, source: &HssBlock) -> bool {
        let (may_run, styles) = match source {
            HssBlock::Line(line) => {
                let is_sung = line.effect.is_empty() || line.effect.contains("araoke");
                let may_run = !line.comment && (self.targets_lines || is_sung);
                (may_run, vec![line.style.as_str()])
            }
            HssBlock::Karaoke(kara) => (!kara.comment, kara.shown_styles().collect()),
            _ => return false,
        };
        if !may_run || !styles.iter().any(|style| self.takes_style(style)) {
            return false;
        }
        if self.targets_lines {
            self.names(source) || self.named.contains(&None)
        } else {
            !self.names(source)
        }
    }

    /// Whether the graph is meant for this Line: it names it, or takes the karaoke of its style.
    pub(crate) fn is_meant_for(&self, line: &LineBlock) -> bool {
        let source = HssBlock::Line(line.clone());
        let is_meant = if self.targets_lines {
            self.names(&source)
        } else {
            has_karaoke_tags(&line.text)
        };
        is_meant && self.runs_on(&source)
    }

    fn names(&self, source: &HssBlock) -> bool {
        let mut named = self.named.iter().flatten();
        named.any(|id| Some(id) == source.id())
    }
}
