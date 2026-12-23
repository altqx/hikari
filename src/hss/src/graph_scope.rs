use crate::id::HssId;
use crate::model::{GraphBlock, HssBlock};
use serde_json::Value;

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

impl GraphScope {
    pub(crate) fn takes_style(&self, style: &str) -> bool {
        self.targets_lines || self.style.as_deref().is_none_or(|own| own == style)
    }

    /// Whether the graph may make Lines from `source`. A comment makes none.
    pub fn runs_on(&self, source: &HssBlock) -> bool {
        let (is_comment, styles) = match source {
            HssBlock::Line(line) => (line.comment, vec![line.style.as_str()]),
            HssBlock::Karaoke(kara) => {
                let own = kara.style.as_str();
                let mut styles = vec![own];
                if !kara.kanji.is_empty() {
                    styles.push(kara.kanji_style.as_deref().unwrap_or(own));
                }
                if kara.translation.is_some() {
                    styles.push(kara.translation_style.as_deref().unwrap_or(own));
                }
                (kara.comment, styles)
            }
            _ => return false,
        };
        if is_comment || !styles.iter().any(|style| self.takes_style(style)) {
            return false;
        }
        let is_named = self
            .named
            .iter()
            .flatten()
            .any(|id| Some(id) == source.id());
        if self.targets_lines {
            is_named || self.named.contains(&None)
        } else {
            !is_named
        }
    }
}
