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

    /// Whether the graph runs on the Lines it names, not on the karaoke of a style.
    pub fn targets_lines(&self) -> bool {
        self.targets_lines
    }

    /// Whether the graph is for the karaoke of `style` and of no other style.
    pub fn is_only_for(&self, style: &str) -> bool {
        !self.targets_lines && self.style.is_some() && self.takes_style(style)
    }

    /// Whether the graph's Lines stand in place of the source's Lines in `style`, once it made some.
    pub fn takes_style(&self, style: &str) -> bool {
        let own = self.style.as_deref();
        self.targets_lines || own.is_none_or(|own| is_same_style(own, style))
    }

    /// Whether the graph may make Lines from `source`. A comment makes none.
    pub fn runs_on(&self, source: &HssBlock) -> bool {
        match source {
            HssBlock::Line(line) => {
                !line.comment && self.takes_line(&line.id, &line.style, &line.effect)
            }
            HssBlock::Karaoke(kara) => {
                !kara.comment && self.takes_karaoke(&kara.id, kara.shown_styles())
            }
            _ => false,
        }
    }

    /// As [`Self::runs_on`], for an ordinary Line that isn't a comment.
    pub fn takes_line(&self, id: &HssId, style: &str, effect: &str) -> bool {
        let is_sung = effect.is_empty() || effect.contains("araoke");
        (self.targets_lines || is_sung) && self.takes_karaoke(id, [style])
    }

    /// As [`Self::runs_on`], for karaoke that isn't a comment and shows Lines in `styles`.
    pub fn takes_karaoke<'a>(&self, id: &HssId, styles: impl IntoIterator<Item = &'a str>) -> bool {
        if !styles.into_iter().any(|style| self.takes_style(style)) {
            return false;
        }
        if self.targets_lines {
            self.names(id) || self.named.contains(&None)
        } else {
            !self.names(id)
        }
    }

    /// Whether the graph is meant for this Line: it names it, or takes the karaoke of its style.
    pub(crate) fn is_meant_for(&self, line: &LineBlock) -> bool {
        let source = HssBlock::Line(line.clone());
        let is_meant = if self.targets_lines {
            self.names(&line.id)
        } else {
            has_karaoke_tags(&line.text)
        };
        is_meant && self.runs_on(&source)
    }

    fn names(&self, source: &HssId) -> bool {
        let mut named = self.named.iter().flatten();
        named.any(|id| id == source)
    }
}

fn split_hashed_image_path(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.trim();
    if let Some((path, hash)) = trimmed.rsplit_once(' ')
        && !path.is_empty()
        && hash.len() == 64
        && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return (path, Some(hash));
    }
    (trimmed, None)
}

fn rewrite_image_nodes(value: &mut Value, rewrite: &mut dyn FnMut(&str) -> String) -> bool {
    let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    for node in nodes {
        let Some(node_type) = node.get("type").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if node_type == "textures.image" {
            if let Some(fields) = node.get_mut("fields").and_then(Value::as_object_mut)
                && let Some(Value::String(raw)) = fields.get("file")
            {
                let next = rewrite(raw);
                if next != *raw {
                    fields.insert("file".to_owned(), Value::String(next));
                    changed = true;
                }
            }
        } else if node_type == "groups.group"
            && let Some(inner) = node.get_mut("fields").and_then(|f| f.get_mut("graph"))
        {
            changed |= rewrite_image_nodes(inner, rewrite);
        }
    }
    changed
}

/// Rewrites the relative paths in `textures.image` nodes of a `[graph]` body, keeping any SHA-256 suffix.
///
/// Returns `Some(updated_body)` only when at least one path changed.
pub fn rewrite_graph_image_paths(
    body: &[String],
    mut rewrite_path: impl FnMut(&mut String),
) -> Option<Vec<String>> {
    let mut parsed: Value = serde_json::from_str(&body.join("\n")).ok()?;
    let changed = rewrite_image_nodes(&mut parsed, &mut |raw| {
        let (path, hash) = split_hashed_image_path(raw);
        if path.is_empty() {
            return raw.to_owned();
        }
        let mut moved = path.to_owned();
        rewrite_path(&mut moved);
        match hash {
            Some(sha) => format!("{moved} {sha}"),
            None => moved,
        }
    });
    changed.then(|| format!("{parsed:#}").lines().map(str::to_owned).collect())
}

/// Compact graph JSON for an ASS Comment Line, stripping `.hss` SHA-256 hashes from `textures.image` fields.
pub(crate) fn graph_body_for_ass(body: &[String]) -> String {
    if let Ok(mut parsed) = serde_json::from_str::<Value>(&body.join("\n"))
        && rewrite_image_nodes(&mut parsed, &mut |raw| {
            split_hashed_image_path(raw).0.to_owned()
        })
        && let Ok(compact) = serde_json::to_string(&parsed)
    {
        return compact;
    }
    body.iter()
        .map(|line| line.trim_start())
        .collect::<Vec<_>>()
        .join(" ")
}
