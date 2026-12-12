use std::path::{Component, Path, PathBuf};

/// The `[Script Info]` key pointing a standalone file at its Honya project folder, relative to the file.
pub const HONYA_PROJECT_KEY: &[u8] = b"Honya Project";

fn trim_spaces(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn has_root_name(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Prefix(_)))
}

fn lexically_normal(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trailing_sep = raw.ends_with('/') || raw.ends_with('\\');
    let mut out: Vec<Component<'_>> = Vec::new();
    let mut has_root = false;
    for comp in path.components() {
        match comp {
            Component::Prefix(_) => out.push(comp),
            Component::RootDir => {
                has_root = true;
                out.push(comp);
            }
            Component::CurDir => {}
            Component::ParentDir => match out.last() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir) => {}
                _ => out.push(comp),
            },
            Component::Normal(_) => out.push(comp),
        }
    }
    let mut result = PathBuf::new();
    if out.is_empty() {
        if has_root {
            result.push(Component::RootDir.as_os_str());
        } else {
            result.push(".");
        }
    } else {
        for comp in &out {
            result.push(comp.as_os_str());
        }
    }
    let ends_with_dot = raw == "." || raw.ends_with("/.") || raw.ends_with("\\.");
    if (trailing_sep || ends_with_dot) && !result.to_string_lossy().ends_with('/') {
        let mut s = result.into_os_string();
        s.push("/");
        result = PathBuf::from(s);
    }
    result
}

fn inside(folder: &Path, root: &Path) -> bool {
    let folder_comps: Vec<Component<'_>> = folder
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    let root_comps: Vec<Component<'_>> = root
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    if folder_comps.len() < root_comps.len() {
        return false;
    }
    folder_comps[..root_comps.len()] == root_comps[..]
}

/// Resolves a Document's Honya project folder (ADR 0030): inside a project, `project_root` or its `glossary` subfolder;
/// outside one, `pointer` relative to `subtitle`'s folder. Returns `None` if neither applies or `glossary` escapes the project.
pub fn honya_folder(
    project_root: Option<&Path>,
    glossary: &str,
    subtitle: Option<&Path>,
    pointer: &str,
) -> Option<PathBuf> {
    if let Some(root) = project_root {
        let norm_root = lexically_normal(root);
        let sub_str = trim_spaces(glossary);
        if sub_str.is_empty() {
            return Some(norm_root);
        }
        let sub = Path::new(sub_str);
        if sub.is_absolute() || has_root_name(sub) {
            return None;
        }
        let folder = lexically_normal(&norm_root.join(sub));
        return inside(&folder, &norm_root).then_some(folder);
    }
    let named_str = trim_spaces(pointer);
    let sub_path = subtitle?;
    if named_str.is_empty() {
        return None;
    }
    let named = Path::new(named_str);
    if has_root_name(named) {
        return None;
    }
    let resolved = if named.is_absolute() {
        lexically_normal(named)
    } else {
        let parent = sub_path.parent().unwrap_or_else(|| Path::new(""));
        lexically_normal(&parent.join(named))
    };
    Some(resolved)
}
