use std::path::{Component, Path, PathBuf};

use hikari_document::SubtitleDocument;
use hikari_settings::{Hub, WindowId, ids};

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

/// Resolves `document`'s Honya project folder using the window's live `translation.glossary` setting.
pub fn honya_folder_for_document(
    settings: &Hub,
    window: WindowId,
    project_root: Option<&Path>,
    document: &SubtitleDocument,
    subtitle: Option<&Path>,
) -> Option<PathBuf> {
    let glossary = settings.text(ids::TRANSLATION_GLOSSARY, window);
    let pointer = document
        .script_info(HONYA_PROJECT_KEY)
        .map(|b| String::from_utf8_lossy(b))
        .unwrap_or_default();
    honya_folder(project_root, &glossary, subtitle, &pointer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_settings::{Defaults, SettingValue};

    fn load_doc(script: &str) -> SubtitleDocument {
        SubtitleDocument::new(load_ass(script.as_bytes()).document)
    }

    #[test]
    fn honya_folder_for_document_follows_translation_glossary_setting() {
        let mut hub = Hub::new(Defaults::default());
        let win = WindowId(1);
        hub.open_window(win, None, false);

        let project = Path::new("/work/show");
        let doc = load_doc("[Script Info]\nScriptType: v4.00+\n[Events]\n");
        assert_eq!(
            honya_folder_for_document(&hub, win, Some(project), &doc, None),
            Some(PathBuf::from("/work/show"))
        );

        hub.set(
            ids::TRANSLATION_GLOSSARY,
            SettingValue::Text("gloss/jp".into()),
        )
        .expect("set translation.glossary");
        assert_eq!(
            honya_folder_for_document(&hub, win, Some(project), &doc, None),
            Some(PathBuf::from("/work/show/gloss/jp"))
        );

        hub.set(
            ids::TRANSLATION_GLOSSARY,
            SettingValue::Text("../outside".into()),
        )
        .expect("set escaping glossary");
        assert_eq!(
            honya_folder_for_document(&hub, win, Some(project), &doc, None),
            None
        );

        let standalone = load_doc(
            "[Script Info]\nScriptType: v4.00+\nHonya Project: ../shared-gloss\n[Events]\n",
        );
        assert_eq!(
            honya_folder_for_document(
                &hub,
                win,
                None,
                &standalone,
                Some(Path::new("/work/ep/01.ass")),
            ),
            Some(PathBuf::from("/work/shared-gloss"))
        );
    }
}
