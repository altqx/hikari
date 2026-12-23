use crate::folders::{BehindDrive, folder_holding, script_in_folder};
use crate::registry::is_builtin_script;
use hikari_lua_protocol::ScriptGuard;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const WINDOWS: bool = cfg!(windows);

pub fn content_sha256(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn file_sha256(path: &str) -> Option<String> {
    std::fs::read(path).ok().map(|bytes| content_sha256(&bytes))
}

fn in_free_folder(guard: &ScriptGuard, path: &str) -> bool {
    guard
        .free_folders
        .iter()
        .any(|folder| script_in_folder(path, folder, WINDOWS))
}

/// Whether `guard` lets the file at `path`, read as `bytes`, run.
pub fn guard_allows(guard: &ScriptGuard, path: &str, bytes: &[u8]) -> bool {
    in_free_folder(guard, path) || guard.approved.contains(&content_sha256(bytes))
}

/// Whether `guard` lets a script load the native library `name`: one the system finds by its name,
/// or one in a free folder. Nobody can review a library, so there is no approval for the others.
pub fn guard_allows_native(guard: &ScriptGuard, name: &str) -> bool {
    allows_native(guard, name, WINDOWS)
}

fn allows_native(guard: &ScriptGuard, name: &str, windows: bool) -> bool {
    let by_name = !name.contains('/') && !(windows && name.contains(['\\', ':']));
    if by_name {
        return true;
    }
    let mut names = vec![name.to_owned()];
    if windows {
        // LoadLibrary adds ".dll" to a name without an extension.
        names.push(format!("{name}.dll"));
    }
    let resolved = |path: &String| std::fs::canonicalize(path).ok();
    let files: Vec<_> = names.iter().filter_map(resolved).collect();
    let folders: Vec<_> = guard.free_folders.iter().filter_map(resolved).collect();
    let is_free = |file: &PathBuf| folders.iter().any(|folder| file.starts_with(folder));
    !files.is_empty() && files.iter().all(is_free)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadPermission {
    Free,
    /// Loads, and the helper checks the bytes of every file it runs.
    Guarded(ScriptGuard),
    Refused,
}

/// A script or include file the user is asked about, with the content they are asked to approve.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AskedFile {
    pub path: String,
    pub sha256: String,
}

/// What the user let in: their own folders, scripts they picked, trusted folders and approved content.
#[derive(Debug, Clone, Default)]
pub struct ScriptApprovals {
    /// Folders whose scripts and includes always run.
    own_folders: Vec<String>,
    pub trusted_folders: Vec<String>,
    behind_drive: Option<BehindDrive>,
    saved: BTreeSet<String>,
    session: BTreeSet<String>,
    picked: BTreeSet<String>,
    once: Option<AskedFile>,
}

fn in_project(script: &str) -> bool {
    Path::new(script)
        .ancestors()
        .skip(1)
        .any(|folder| folder.join(".hikari").is_dir())
}

impl ScriptApprovals {
    pub fn new(own_folders: Vec<String>, behind_drive: Option<BehindDrive>) -> Self {
        Self {
            own_folders,
            behind_drive,
            ..Self::default()
        }
    }

    fn in_project(&self, script: &str) -> bool {
        let behind_drive = self.behind_drive.filter(|_| WINDOWS);
        in_project(script)
            || behind_drive
                .and_then(|resolve| resolve(script, &self.trusted_folders))
                .is_some_and(|script| in_project(&script))
    }

    /// The rule for loading a script; every load goes through it.
    ///
    /// A script inside a Project runs only with approved content, because a pull or a sync can change
    /// it. Elsewhere a picked script and one in a trusted folder run as they are.
    pub fn permission(&self, script: &str) -> LoadPermission {
        let within = |folders: &[String]| {
            folder_holding(script, folders, WINDOWS, self.behind_drive).is_some()
        };
        if is_builtin_script(script) || within(&self.own_folders) {
            return LoadPermission::Free;
        }
        if !self.in_project(script)
            && (self.picked.contains(script) || within(&self.trusted_folders))
        {
            return LoadPermission::Free;
        }
        let Some(sha256) = file_sha256(script) else {
            return LoadPermission::Refused;
        };
        let once = self.once.as_ref();
        if once.is_some_and(|once| once.path == script && once.sha256 == sha256) {
            let mut guard = self.guard();
            guard.approved.push(sha256);
            return LoadPermission::Guarded(guard);
        }
        if self.approved(&sha256) {
            return LoadPermission::Guarded(self.guard());
        }
        LoadPermission::Refused
    }

    fn approved(&self, sha256: &str) -> bool {
        self.saved.contains(sha256) || self.session.contains(sha256)
    }

    fn guard(&self) -> ScriptGuard {
        ScriptGuard {
            free_folders: self.own_folders.clone(),
            approved: self.saved.union(&self.session).cloned().collect(),
        }
    }

    /// The readable files among `paths` that may not load yet, each once.
    pub fn to_ask(&self, paths: &[String]) -> Vec<AskedFile> {
        let mut seen = BTreeSet::new();
        paths
            .iter()
            .filter(|path| seen.insert(path.as_str()))
            .filter(|path| self.permission(path) == LoadPermission::Refused)
            .filter_map(|path| {
                Some(AskedFile {
                    path: path.clone(),
                    sha256: file_sha256(path)?,
                })
            })
            .collect()
    }

    pub fn pick(&mut self, script: &str) {
        self.picked.insert(script.to_owned());
        if self.in_project(script)
            && let Some(sha256) = file_sha256(script)
        {
            self.session.insert(sha256);
        }
    }

    pub fn approve_for_session(&mut self, files: &[AskedFile]) {
        self.session
            .extend(files.iter().map(|file| file.sha256.clone()));
    }

    /// Lets `script` load with exactly `text`, until [`Self::end_approval`].
    pub fn approve_once(&mut self, script: &str, text: &[u8]) {
        self.once = Some(AskedFile {
            path: script.to_owned(),
            sha256: content_sha256(text),
        });
    }

    pub fn end_approval(&mut self) {
        self.once = None;
    }

    pub fn set_saved(&mut self, saved: impl IntoIterator<Item = String>) {
        self.saved = saved.into_iter().collect();
    }
}

/// Lua and MoonScript files under `folder`, at most `limit`, sorted; links are left out.
pub fn script_files_under(folder: &Path, limit: usize) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(dir) = folders.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let is_script = path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("lua") || ext.eq_ignore_ascii_case("moon")
            });
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() && is_script {
                if files.len() == limit {
                    files.sort();
                    return files;
                }
                files.push(path.to_string_lossy().into_owned());
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("hikari-approval-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn write(&self, name: &str, text: &str) -> String {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_project_script_runs_only_with_approved_content() {
        let files = Folder::new("project");
        let script = files.write("proj/.hikari/automation/autoload/a.lua", "one");
        let mut approvals = ScriptApprovals {
            trusted_folders: vec![files.path("proj")],
            ..ScriptApprovals::default()
        };
        assert_eq!(approvals.permission(&script), LoadPermission::Refused);

        let asked = approvals.to_ask(&[script.clone(), script.clone()]);
        assert_eq!(asked.len(), 1);
        approvals.approve_for_session(&asked);
        let LoadPermission::Guarded(guard) = approvals.permission(&script) else {
            panic!("approved content must load guarded");
        };
        assert!(guard_allows(&guard, &script, b"one"));
        assert!(!guard_allows(&guard, &script, b"two"));

        files.write("proj/.hikari/automation/autoload/a.lua", "two");
        assert_eq!(approvals.permission(&script), LoadPermission::Refused);
        approvals.pick(&script);
        files.write("proj/.hikari/automation/autoload/a.lua", "three");
        assert_eq!(approvals.permission(&script), LoadPermission::Refused);

        approvals.approve_once(&script, b"three");
        let copy = files.write("proj/copy.lua", "three");
        let LoadPermission::Guarded(guard) = approvals.permission(&script) else {
            panic!("the text approved for one run must load guarded");
        };
        assert!(guard_allows(&guard, &script, b"three"));
        assert!(!guard_allows(&guard, &script, b"four"));
        assert_eq!(approvals.permission(&copy), LoadPermission::Refused);
        approvals.end_approval();
        assert_eq!(approvals.permission(&script), LoadPermission::Refused);
    }

    #[test]
    fn a_native_library_is_checked_as_the_file_windows_opens() {
        let files = Folder::new("native");
        files.write("proj/x.dll", "");
        files.write("free/a.dll", "");
        let guard = ScriptGuard {
            free_folders: vec![files.path("free")],
            approved: Vec::new(),
        };
        let cases = [
            ("proj/x.dll", false),
            ("proj/x", false),
            ("free/../proj/x", false),
            ("proj/missing", false),
            ("free/a.dll", true),
            ("free/a", true),
        ];
        for (name, allowed) in cases {
            assert_eq!(
                allows_native(&guard, &files.path(name), true),
                allowed,
                "{name}"
            );
        }
        assert!(allows_native(&guard, "user32", true));
    }

    #[test]
    fn own_picked_and_trusted_scripts_run_outside_a_project() {
        let files = Folder::new("own");
        let own = files.write("user/autoload/a.lua", "a");
        let trusted = files.write("tools/b.lua", "b");
        let picked = files.write("other/c.lua", "c");
        let beside = files.write("other/d.lua", "d");
        let mut approvals = ScriptApprovals {
            own_folders: vec![files.path("user/autoload")],
            trusted_folders: vec![files.path("tools")],
            ..ScriptApprovals::default()
        };
        approvals.pick(&picked);
        for script in [&own, &trusted, &picked] {
            assert_eq!(approvals.permission(script), LoadPermission::Free);
        }
        for script in [beside, files.path("user/autoload/../../other/d.lua")] {
            assert_eq!(approvals.permission(&script), LoadPermission::Refused);
        }
    }
}
