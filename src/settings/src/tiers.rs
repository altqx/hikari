use std::path::{Path, PathBuf};

/// Storage tier for shared items that can live in a Project or in the user's profile (ADR 0030).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Tier {
    Project,
    #[default]
    Mine,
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

/// Path where store `id` keeps its Project copy, or `None` for other stores or an empty root.
pub fn project_path_of(id: &str, project_root: &Path) -> Option<PathBuf> {
    let path = match id {
        "styleCatalogs" => ".hikari/catalogs",
        "fontCatalogs" => ".hikari/catalogs/fonts.toml",
        "layouts" => ".hikari/layouts.json",
        "shapes" => ".hikari/shapes.toml",
        "tags" => ".hikari/tags.toml",
        "shiftPresets" => ".hikari/presets.toml",
        _ => return None,
    };
    if project_root.as_os_str().is_empty() {
        return None;
    }
    Some(project_root.join(path))
}
