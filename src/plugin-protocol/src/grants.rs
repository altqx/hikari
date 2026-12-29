use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const MAX_RELATIVE_PATH: usize = 1024;
pub const MAX_FOLDER_ENTRIES: usize = 4096;

const FORBIDDEN_CHARS: &str = "\\:*?\"<>|";

const WINDOWS_RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn reserved_on_windows(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part);
    WINDOWS_RESERVED
        .iter()
        .any(|r| stem.eq_ignore_ascii_case(r))
}

fn good_name(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 255
        && !part
            .bytes()
            .any(|b| b < 0x20 || b == 0x7F || FORBIDDEN_CHARS.as_bytes().contains(&b))
        && !part.ends_with('.')
        && !part.ends_with(' ')
        && !reserved_on_windows(part)
}

fn in_quotes(s: &str) -> String {
    format!("\u{201C}{s}\u{201D}")
}

fn weakly_canonical(path: &Path) -> std::io::Result<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Ok(canon);
    }
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }
    let mut out = if existing.as_os_str().is_empty() {
        PathBuf::new()
    } else {
        std::fs::canonicalize(&existing)?
    };
    for part in missing.into_iter().rev() {
        out.push(part);
    }
    Ok(out)
}

/// Resolves `relative` inside `folder`, rejecting traversal, invalid path parts,
/// trailing slashes, and symlinks that escape the canonical root.
pub fn path_inside(folder: &Path, relative: &str) -> Result<PathBuf, String> {
    if relative.len() > MAX_RELATIVE_PATH {
        return Err(format!("the path is longer than {MAX_RELATIVE_PATH} bytes"));
    }
    let root = std::fs::canonicalize(folder).map_err(|_| "the folder isn't there".to_owned())?;
    let mut target = root.clone();
    let mut rest = relative;
    while !rest.is_empty() {
        let (part, next) = match rest.split_once('/') {
            Some((p, n)) => {
                if n.is_empty() {
                    return Err(format!("{} ends with a slash", in_quotes(relative)));
                }
                (p, n)
            }
            None => (rest, ""),
        };
        if !good_name(part) {
            return Err(format!(
                "{} has a part HikariSub refuses: {}",
                in_quotes(relative),
                in_quotes(part)
            ));
        }
        target.push(part);
        rest = next;
    }
    let real = weakly_canonical(&target)
        .map_err(|_| format!("{} can't be followed", in_quotes(relative)))?;
    if !real.starts_with(&root) {
        return Err(format!("{} leads outside the folder", in_quotes(relative)));
    }
    Ok(real)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub folder: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderEntries {
    pub entries: Vec<FolderEntry>,
    pub truncated: bool,
}

/// Lists directory entries inside `real` while filtering out any symlink escaping `root`.
pub fn folder_entries(root: &Path, real: &Path) -> Option<FolderEntries> {
    let canonical_root = std::fs::canonicalize(root).ok()?;
    let read_dir = std::fs::read_dir(real).ok()?;
    let mut out = FolderEntries::default();
    for entry in read_dir.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && meta.file_type().is_symlink()
        {
            let Ok(target) = weakly_canonical(&path) else {
                continue;
            };
            if !target.starts_with(&canonical_root) {
                continue;
            }
        }
        if out.entries.len() == MAX_FOLDER_ENTRIES {
            out.truncated = true;
            break;
        }
        let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        out.entries.push(FolderEntry {
            name,
            folder: is_dir,
        });
    }
    out.entries.sort_by(|a, b| a.name.cmp(&b.name));
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GrantScope {
    ApiRead,
    ApiWrite,
    AllDocuments,
    Files,
    Network,
    VcsRead,
    VcsWrite,
    Hosts,
    Background,
    Programs,
    Presence,
    WebView,
}

const VCS_READS: [&str; 9] = [
    "vcs.refs",
    "vcs.show",
    "vcs.status",
    "vcs.diff",
    "vcs.log",
    "vcs.line_history",
    "vcs.repositories",
    "vcs.stashes",
    "vcs.remotes",
];

impl GrantScope {
    pub fn for_operation(operation: &str) -> Self {
        if VCS_READS.contains(&operation) {
            Self::VcsRead
        } else if operation.starts_with("vcs.") {
            Self::VcsWrite
        } else if operation.starts_with("hosts.") {
            Self::Hosts
        } else if operation.starts_with("presence.") {
            Self::Presence
        } else if operation.starts_with("files.") {
            Self::Files
        } else if operation.starts_with("programs.") {
            Self::Programs
        } else if matches!(
            operation,
            "document.apply"
                | "document.group_begin"
                | "document.group_end"
                | "selection.set"
                | "problems.set"
                | "problems.clear"
                | "marks.set"
                | "marks.clear"
        ) {
            Self::ApiWrite
        } else {
            Self::ApiRead
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrantSet {
    scopes: HashSet<GrantScope>,
}

impl GrantSet {
    pub fn allow(&mut self, scope: GrantScope) {
        self.scopes.insert(scope);
    }

    pub fn has(&self, scope: GrantScope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn allows_operation(&self, operation: &str) -> bool {
        self.scopes.contains(&GrantScope::for_operation(operation))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_tree(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("hikari-grants-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let outside = root.join("outside");
        std::fs::create_dir_all(data.join("notes")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(data.join("notes/today.txt"), "today").unwrap();
        std::fs::write(outside.join("secret.txt"), "secret").unwrap();
        (root, data, outside)
    }

    #[test]
    fn a_folder_is_listed_read_and_written_by_relative_paths() {
        let (root, data, _) = temp_tree("rw");
        let notes_dir = path_inside(&data, "notes").unwrap();
        let entries = folder_entries(&data, &notes_dir).unwrap();
        assert_eq!(
            entries.entries,
            vec![FolderEntry {
                name: "today.txt".into(),
                folder: false
            }]
        );

        let file_path = path_inside(&data, "notes/today.txt").unwrap();
        assert_eq!(std::fs::read_to_string(&file_path).unwrap(), "today");

        let new_file = path_inside(&data, "new/later.txt").unwrap();
        std::fs::create_dir_all(new_file.parent().unwrap()).unwrap();
        std::fs::write(&new_file, "later").unwrap();
        assert_eq!(
            std::fs::read_to_string(data.join("new/later.txt")).unwrap(),
            "later"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_listing_is_cut_only_past_4096_entries() {
        let (root, data, _) = temp_tree("many");
        let many = data.join("many");
        std::fs::create_dir(&many).unwrap();
        for i in 0..4096 {
            std::fs::File::create(many.join(format!("{i:04}"))).unwrap();
        }
        let full = folder_entries(&data, &many).unwrap();
        assert_eq!((full.entries.len(), full.truncated), (4096, false));
        std::fs::File::create(many.join("4096")).unwrap();
        let cut = folder_entries(&data, &many).unwrap();
        assert_eq!((cut.entries.len(), cut.truncated), (4096, true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_outside_the_folder_is_reached() {
        let (root, data, _) = temp_tree("bounds");
        assert!(path_inside(&data, "..").is_err());
        assert!(path_inside(&data, "../outside/secret.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn links_that_lead_outside_are_refused() {
        #[cfg(unix)]
        {
            let (root, data, outside) = temp_tree("links");
            std::os::unix::fs::symlink(&outside, data.join("door")).unwrap();
            std::os::unix::fs::symlink(outside.join("secret.txt"), data.join("key.txt")).unwrap();
            let entries = folder_entries(&data, &data).unwrap();
            assert_eq!(
                entries.entries,
                vec![FolderEntry {
                    name: "notes".into(),
                    folder: true
                }]
            );
            for rel in ["door", "key.txt", "door/secret.txt"] {
                assert!(
                    path_inside(&data, rel)
                        .unwrap_err()
                        .ends_with("leads outside the folder"),
                    "{rel}"
                );
            }
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
