use hikari_hss::{ChapterBlock, HssId};
use std::collections::HashMap;

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Parent {
    Edition(usize),
    Chapter(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    OnPath,
    Done,
}

/// Where each chapter goes. A missing parent, a cycle or nesting deeper than [`MAX_DEPTH`] gives the default edition.
pub(crate) fn parents(
    chapters: &[&ChapterBlock],
    editions: &[&HssId],
    default_edition: usize,
) -> Vec<Parent> {
    let edition_at: HashMap<&HssId, usize> = editions
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let chapter_at: HashMap<&HssId, usize> = chapters
        .iter()
        .enumerate()
        .map(|(i, c)| (&c.id, i))
        .collect();
    let default = Parent::Edition(default_edition);
    let mut parents: Vec<Parent> = chapters
        .iter()
        .map(|chapter| {
            let Some(id) = &chapter.parent else {
                return default;
            };
            edition_at
                .get(id)
                .map(|&i| Parent::Edition(i))
                .or_else(|| chapter_at.get(id).map(|&i| Parent::Chapter(i)))
                .unwrap_or(default)
        })
        .collect();

    let mut visits = vec![Visit::New; chapters.len()];
    let mut depths = vec![0; chapters.len()];
    for start in 0..chapters.len() {
        let mut path = Vec::new();
        let mut at = start;
        while visits[at] == Visit::New {
            visits[at] = Visit::OnPath;
            path.push(at);
            if let Parent::Chapter(parent) = parents[at] {
                at = parent;
            }
        }
        if visits[at] == Visit::OnPath
            && matches!(parents[at], Parent::Chapter(_))
            && let Some(first) = path.iter().position(|&i| i == at)
        {
            for &member in &path[first..] {
                parents[member] = default;
            }
        }
        for &chapter in path.iter().rev() {
            visits[chapter] = Visit::Done;
            if let Parent::Chapter(parent) = parents[chapter] {
                depths[chapter] = depths[parent] + 1;
                if depths[chapter] >= MAX_DEPTH {
                    parents[chapter] = default;
                    depths[chapter] = 0;
                }
            }
        }
    }
    parents
}
