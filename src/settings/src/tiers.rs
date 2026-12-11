use std::path::{Path, PathBuf};

/// Storage tier for shared items that can live in a Project or in the user's profile (ADR 0030).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tier {
    Project,
    #[default]
    Mine,
}

/// How a store combines its Project and user tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TierRule {
    HiddenByName,
    Merged,
    PerKey,
}

/// Resolution when copying or moving an item into a tier that already has its name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ClashAction {
    Replace,
    Rename,
    #[default]
    Skip,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClashChoice {
    pub action: ClashAction,
    pub new_name: String,
}

/// A named entry annotated with its tier and whether a Project entry of the same name hides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TieredName {
    pub name: String,
    pub tier: Tier,
    pub hidden: bool,
}

/// Tier metadata carried by each item in a hidden-by-name list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TierMark {
    pub tier: Tier,
    pub hidden: bool,
}

/// Accessor implemented by items stored in a combined Project + Mine list.
pub trait HasTierMark {
    fn tier_mark(&self) -> TierMark;
    fn tier_mark_mut(&mut self) -> &mut TierMark;
}

/// Metadata describing whether a named store participates in the Project tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierStore {
    pub id: &'static str,
    pub rule: Option<TierRule>,
    pub project_path: &'static str,
}

const TIER_STORES: &[TierStore] = &[
    TierStore {
        id: "styleCatalogs",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/catalogs",
    },
    TierStore {
        id: "fontCatalogs",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/catalogs/fonts.toml",
    },
    TierStore {
        id: "layouts",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/layouts.json",
    },
    TierStore {
        id: "shapes",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/shapes.toml",
    },
    TierStore {
        id: "tags",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/tags.toml",
    },
    TierStore {
        id: "dialogPresets",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/presets.toml",
    },
    TierStore {
        id: "shiftPresets",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/presets.toml",
    },
    TierStore {
        id: "postprocessorPresets",
        rule: Some(TierRule::HiddenByName),
        project_path: ".hikari/presets.toml",
    },
    TierStore {
        id: "dictionary",
        rule: Some(TierRule::Merged),
        project_path: ".hikari/dictionary.txt",
    },
    TierStore {
        id: "exportDefault",
        rule: Some(TierRule::PerKey),
        project_path: ".hikari/project.toml",
    },
    TierStore {
        id: "translationPair",
        rule: Some(TierRule::PerKey),
        project_path: ".hikari/project.toml",
    },
    TierStore {
        id: "hotkeys",
        rule: None,
        project_path: "",
    },
    TierStore {
        id: "aiProviders",
        rule: None,
        project_path: "",
    },
    TierStore {
        id: "aiThreads",
        rule: None,
        project_path: "",
    },
    TierStore {
        id: "recentFiles",
        rule: None,
        project_path: "",
    },
    TierStore {
        id: "windowState",
        rule: None,
        project_path: "",
    },
    TierStore {
        id: "hunspellDictionaries",
        rule: None,
        project_path: "",
    },
];

pub const fn other_tier(tier: Tier) -> Tier {
    match tier {
        Tier::Project => Tier::Mine,
        Tier::Mine => Tier::Project,
    }
}

/// Lists Project names first, then Mine names, marking Mine entries hidden when shadowed by Project.
pub fn hide_by_name<S: AsRef<str>>(project: &[S], mine: &[S]) -> Vec<TieredName> {
    let mut out = Vec::with_capacity(project.len() + mine.len());
    for name in project {
        out.push(TieredName {
            name: name.as_ref().to_owned(),
            tier: Tier::Project,
            hidden: false,
        });
    }
    for name in mine {
        let hidden = project.iter().any(|p| p.as_ref() == name.as_ref());
        out.push(TieredName {
            name: name.as_ref().to_owned(),
            tier: Tier::Mine,
            hidden,
        });
    }
    out
}

/// Resolves `name` to `Tier::Project` when present there, else `Tier::Mine`, else `None`.
pub fn resolve_by_name<S: AsRef<str>>(project: &[S], mine: &[S], name: &str) -> Option<Tier> {
    if project.iter().any(|p| p.as_ref() == name) {
        Some(Tier::Project)
    } else if mine.iter().any(|m| m.as_ref() == name) {
        Some(Tier::Mine)
    } else {
        None
    }
}

pub fn numbered_name(base: &str, n: usize) -> String {
    format!("{base} ({n})")
}

/// Computes the name an item copied into a tier lands under, or `None` when skipped.
pub fn landing_name<S: AsRef<str>>(
    taken: &[S],
    name: &str,
    choice: &ClashChoice,
) -> Option<String> {
    landing_name_by(taken, name, choice, |a, b| a == b)
}

/// Computes the landing name using a custom equality predicate (e.g. case-folding).
pub fn landing_name_by<S: AsRef<str>>(
    taken: &[S],
    name: &str,
    choice: &ClashChoice,
    mut same: impl FnMut(&str, &str) -> bool,
) -> Option<String> {
    let mut is_taken = |candidate: &str| taken.iter().any(|t| same(t.as_ref(), candidate));
    if !is_taken(name) {
        return Some(name.to_owned());
    }
    match choice.action {
        ClashAction::Replace => Some(name.to_owned()),
        ClashAction::Skip => None,
        ClashAction::Rename => {
            let base = if choice.new_name.is_empty() {
                name
            } else {
                choice.new_name.as_str()
            };
            if !is_taken(base) {
                return Some(base.to_owned());
            }
            for n in 2usize.. {
                let next = numbered_name(base, n);
                if !is_taken(&next) {
                    return Some(next);
                }
            }
            None
        }
    }
}

/// Recomputes `hidden` on all Mine items against Project items in `all`.
pub fn mark_hidden<T: HasTierMark>(
    all: &mut [T],
    mut name_of: impl FnMut(&T) -> &str,
    mut same: impl FnMut(&str, &str) -> bool,
) {
    let project_names: Vec<String> = all
        .iter()
        .filter(|item| item.tier_mark().tier == Tier::Project)
        .map(|item| name_of(item).to_owned())
        .collect();
    for item in all.iter_mut() {
        let is_mine = item.tier_mark().tier == Tier::Mine;
        let hidden = is_mine && {
            let candidate = name_of(item);
            project_names.iter().any(|p| same(p, candidate))
        };
        item.tier_mark_mut().hidden = hidden;
    }
}

/// Combines Project items followed by Mine items and marks hidden Mine entries.
pub fn combine_tiers<T: HasTierMark>(
    mut project: Vec<T>,
    mut mine: Vec<T>,
    name_of: impl FnMut(&T) -> &str,
    same: impl FnMut(&str, &str) -> bool,
) -> Vec<T> {
    for item in &mut project {
        item.tier_mark_mut().tier = Tier::Project;
    }
    for item in &mut mine {
        item.tier_mark_mut().tier = Tier::Mine;
    }
    project.extend(mine);
    mark_hidden(&mut project, name_of, same);
    project
}

pub fn items_in<T: HasTierMark + Clone>(all: &[T], tier: Tier) -> Vec<T> {
    all.iter()
        .filter(|item| item.tier_mark().tier == tier)
        .cloned()
        .collect()
}

pub fn visible_items<T: HasTierMark + Clone>(all: &[T]) -> Vec<T> {
    all.iter()
        .filter(|item| !item.tier_mark().hidden)
        .cloned()
        .collect()
}

/// Index where a newly inserted item of `tier` belongs: after the last Project item, or at the end.
pub fn tier_end<T: HasTierMark>(all: &[T], tier: Tier) -> usize {
    match tier {
        Tier::Mine => all.len(),
        Tier::Project => all
            .iter()
            .filter(|item| item.tier_mark().tier == Tier::Project)
            .count(),
    }
}

/// Index of the visible item matching `name`: the Project entry if present, else the first Mine entry.
pub fn resolve_item<T: HasTierMark>(
    all: &[T],
    name: &str,
    mut name_of: impl FnMut(&T) -> &str,
    mut same: impl FnMut(&str, &str) -> bool,
) -> Option<usize> {
    let mut mine = None;
    for (i, item) in all.iter().enumerate() {
        if !same(name_of(item), name) {
            continue;
        }
        if item.tier_mark().tier == Tier::Project {
            return Some(i);
        }
        if mine.is_none() {
            mine = Some(i);
        }
    }
    mine
}

/// Index of the item in the other tier with the same name as `all[index]`, if any.
pub fn other_tier_clash<T: HasTierMark>(
    all: &[T],
    index: usize,
    mut name_of: impl FnMut(&T) -> &str,
    mut same: impl FnMut(&str, &str) -> bool,
) -> Option<usize> {
    let source = all.get(index)?;
    let target_tier = other_tier(source.tier_mark().tier);
    let source_name = name_of(source).to_owned();
    all.iter()
        .enumerate()
        .find(|(_, item)| item.tier_mark().tier == target_tier && same(name_of(item), &source_name))
        .map(|(i, _)| i)
}

/// Copies or moves `all[index]` into the other tier using `choice`, returning its landed index.
pub fn send_to_other_tier<T: HasTierMark + Clone>(
    all: &mut Vec<T>,
    mut index: usize,
    choice: &ClashChoice,
    move_item: bool,
    mut name_of: impl FnMut(&T) -> &str,
    mut rename: impl FnMut(&mut T, &str),
    mut same: impl FnMut(&str, &str) -> bool,
) -> Option<usize> {
    if index >= all.len() {
        return None;
    }
    let to = other_tier(all[index].tier_mark().tier);
    let taken: Vec<String> = all
        .iter()
        .filter(|item| item.tier_mark().tier == to)
        .map(|item| name_of(item).to_owned())
        .collect();
    let source_name = name_of(&all[index]).to_owned();
    let landed = landing_name_by(&taken, &source_name, choice, &mut same)?;

    let mut copy = all[index].clone();
    *copy.tier_mark_mut() = TierMark {
        tier: to,
        hidden: false,
    };
    rename(&mut copy, &landed);

    let replaced = all
        .iter()
        .position(|item| item.tier_mark().tier == to && same(name_of(item), &landed));
    let mut at = match replaced {
        Some(pos) => {
            all[pos] = copy;
            pos
        }
        None => {
            let pos = tier_end(all, to);
            all.insert(pos, copy);
            if pos <= index {
                index += 1;
            }
            pos
        }
    };
    if move_item {
        all.remove(index);
        if index < at {
            at -= 1;
        }
    }
    mark_hidden(all, name_of, same);
    Some(at)
}

pub fn tier_stores() -> &'static [TierStore] {
    TIER_STORES
}

pub fn tier_store(id: &str) -> Option<&'static TierStore> {
    TIER_STORES.iter().find(|store| store.id == id)
}

/// Path where store `id` keeps its Project copy, or `None` for user-only stores or an empty root.
pub fn project_path_of(id: &str, project_root: &Path) -> Option<PathBuf> {
    let store = tier_store(id)?;
    store.rule?;
    if project_root.as_os_str().is_empty() {
        return None;
    }
    Some(project_root.join(store.project_path))
}
