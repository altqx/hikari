use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::path::{Path, PathBuf};

#[inline(always)]
fn fx_hash_bytes(mut bytes: &[u8]) -> u64 {
    const K: u64 = 0x517cc1b727220a95;
    let mut h = bytes.len() as u64;
    while bytes.len() >= 8 {
        let chunk = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
        h = (h.rotate_left(5) ^ chunk).wrapping_mul(K);
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let chunk = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
        h = (h.rotate_left(5) ^ chunk).wrapping_mul(K);
        bytes = &bytes[4..];
    }
    for &b in bytes {
        h = (h.rotate_left(5) ^ b as u64).wrapping_mul(K);
    }
    h
}

const EMPTY_BUCKET: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Bucket {
    hash: u32,
    index: u32,
}

impl Default for Bucket {
    fn default() -> Self {
        Self {
            hash: 0,
            index: EMPTY_BUCKET,
        }
    }
}

#[derive(Default)]
struct CompactIndex {
    buckets: Vec<Bucket>,
    count: usize,
}

impl CompactIndex {
    fn grow(&mut self) {
        let new_cap = (self.buckets.len() * 2).max(16);
        let mask = new_cap - 1;
        let mut buckets = vec![Bucket::default(); new_cap];
        for b in &self.buckets {
            if b.index == EMPTY_BUCKET {
                continue;
            }
            let mut slot = (b.hash as usize) & mask;
            while buckets[slot].index != EMPTY_BUCKET {
                slot = (slot + 1) & mask;
            }
            buckets[slot] = *b;
        }
        self.buckets = buckets;
    }

    #[inline(always)]
    fn find(&self, hash: u64, mut matches: impl FnMut(usize) -> bool) -> Option<usize> {
        let len = self.buckets.len();
        if len == 0 {
            return None;
        }
        let tag = (hash ^ (hash >> 32)) as u32;
        let mask = len - 1;
        let mut slot = (tag as usize) & mask;
        loop {
            let b = self.buckets[slot];
            if b.index == EMPTY_BUCKET {
                return None;
            }
            let idx = b.index as usize;
            if b.hash == tag && matches(idx) {
                return Some(idx);
            }
            slot = (slot + 1) & mask;
        }
    }

    fn insert(&mut self, idx: usize, hash: u64) {
        self.count += 1;
        if self.count * 3 >= self.buckets.len() {
            self.grow();
        }
        let tag = (hash ^ (hash >> 32)) as u32;
        let mask = self.buckets.len() - 1;
        let mut slot = (tag as usize) & mask;
        while self.buckets[slot].index != EMPTY_BUCKET {
            slot = (slot + 1) & mask;
        }
        self.buckets[slot] = Bucket {
            hash: tag,
            index: idx as u32,
        };
    }
}

#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.0 = fx_hash_bytes(bytes);
    }
}

type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<FxHasher>>;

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

pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let below_no_folder = pattern.strip_prefix("**/");
    glob_match_bytes(pattern.as_bytes(), text.as_bytes())
        || below_no_folder.is_some_and(|rest| glob_matches(rest, text))
}

fn glob_match_bytes(pattern: &[u8], text: &[u8]) -> bool {
    if pattern.is_empty() {
        return text.is_empty();
    }
    if pattern.starts_with(b"/**/") && glob_match_bytes(&pattern[3..], text) {
        return true;
    }
    if pattern.starts_with(b"**") {
        for skip in 0..=text.len() {
            if glob_match_bytes(&pattern[2..], &text[skip..]) {
                return true;
            }
        }
        return false;
    }
    if pattern[0] == b'*' {
        for skip in 0..=text.len() {
            if glob_match_bytes(&pattern[1..], &text[skip..]) {
                return true;
            }
            if skip < text.len() && text[skip] == b'/' {
                return false;
            }
        }
        return false;
    }
    if text.is_empty() {
        return false;
    }
    if pattern[0] == b'?' {
        let is_inside_char = |byte: &&u8| **byte & 0xC0 == 0x80;
        let char_len = 1 + text[1..].iter().take_while(is_inside_char).count();
        return text[0] != b'/' && glob_match_bytes(&pattern[1..], &text[char_len..]);
    }
    pattern[0].eq_ignore_ascii_case(&text[0]) && glob_match_bytes(&pattern[1..], &text[1..])
}

pub fn excluded_path(relative: &str, folder: bool, globs: &[String]) -> bool {
    for glob in globs {
        let folders_only = glob.ends_with('/');
        let core = glob.strip_suffix('/').unwrap_or(glob);
        if core.is_empty() {
            continue;
        }
        let anchored = core.contains('/');
        let core = core.strip_prefix('/').unwrap_or(core);
        let mut start = 0usize;
        while start <= relative.len() {
            let end = relative[start..]
                .find('/')
                .map_or(relative.len(), |i| start + i);
            let is_folder = end < relative.len() || folder;
            let candidate = if anchored {
                &relative[..end]
            } else {
                &relative[start..end]
            };
            if (!folders_only || is_folder) && glob_matches(core, candidate) {
                return true;
            }
            if end == relative.len() {
                break;
            }
            start = end + 1;
        }
    }
    false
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
    operations: HashSet<String>,
}

impl GrantSet {
    pub fn allow(&mut self, scope: GrantScope) {
        self.scopes.insert(scope);
    }

    pub fn allow_operation(&mut self, op: impl Into<String>) {
        self.operations.insert(op.into());
    }

    pub fn has(&self, scope: GrantScope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn allows_operation(&self, operation: &str) -> bool {
        if self.operations.contains(operation) {
            return true;
        }
        self.scopes.contains(&GrantScope::for_operation(operation))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileGrant {
    pub handle: String,
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderGrant {
    pub handle: String,
    pub path: PathBuf,
    pub name: String,
    pub writable: bool,
}

#[derive(Default)]
struct CallerGrants {
    caller: String,
    active: bool,
    files: Vec<FileGrant>,
    file_index: CompactIndex,
    folders: Vec<FolderGrant>,
    folder_id_by_path: FxMap<PathBuf, usize>,
}

/// Per-caller indexed file & folder grant store with O(1) lookup, re-grant deduplication,
/// and a monotonic version counter.
#[derive(Default)]
pub struct GrantStore {
    caller_ids: FxMap<String, usize>,
    callers: Vec<CallerGrants>,
    version: u64,
}

#[inline(always)]
fn parse_handle_index(handle: &str, prefix: u8) -> Option<usize> {
    let bytes = handle.as_bytes();
    if bytes.len() < 2 || bytes.len() > 16 || bytes[0] != prefix {
        return None;
    }
    let mut n = 0usize;
    for &b in &bytes[1..] {
        let d = b.wrapping_sub(b'0');
        if d > 9 {
            return None;
        }
        n = n * 10 + d as usize;
    }
    n.checked_sub(1)
}

impl GrantStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    #[inline(always)]
    fn find_caller_slot(&self, caller: &str) -> Option<usize> {
        if self.callers.len() <= 8 {
            return self
                .callers
                .iter()
                .position(|c| c.active && c.caller == caller);
        }
        self.caller_ids.get(caller).copied()
    }

    #[inline(always)]
    fn caller_slot(&mut self, caller: &str) -> usize {
        if let Some(slot) = self.find_caller_slot(caller) {
            return slot;
        }
        self.insert_caller_slot(caller)
    }

    #[cold]
    fn insert_caller_slot(&mut self, caller: &str) -> usize {
        let slot = self.callers.len();
        self.callers.push(CallerGrants {
            caller: caller.to_owned(),
            active: true,
            ..Default::default()
        });
        self.caller_ids.insert(caller.to_owned(), slot);
        slot
    }

    #[inline(always)]
    fn caller(&self, caller: &str) -> Option<&CallerGrants> {
        let slot = self.find_caller_slot(caller)?;
        let entry = self.callers.get(slot)?;
        entry.active.then_some(entry)
    }

    #[inline]
    pub fn grant_file(&mut self, caller: &str, path: &str, writable: bool) -> &str {
        let slot = self.caller_slot(caller);
        let hash = fx_hash_bytes(path.as_bytes());
        let found = {
            let entry = &self.callers[slot];
            entry
                .file_index
                .find(hash, |idx| entry.files[idx].path == path)
        };
        if let Some(idx) = found {
            if writable && !self.callers[slot].files[idx].writable {
                self.callers[slot].files[idx].writable = true;
                self.version += 1;
            }
            return &self.callers[slot].files[idx].handle;
        }
        self.insert_file_grant(slot, path, writable, hash)
    }

    #[cold]
    fn insert_file_grant(&mut self, slot: usize, path: &str, writable: bool, hash: u64) -> &str {
        let entry = &mut self.callers[slot];
        let idx = entry.files.len();
        let handle = format!("f{}", idx + 1);
        entry.files.push(FileGrant {
            handle,
            path: path.to_owned(),
            writable,
        });
        entry.file_index.insert(idx, hash);
        self.version += 1;
        &entry.files[idx].handle
    }

    #[inline]
    pub fn granted_path(&self, caller: &str, handle: &str) -> Option<&FileGrant> {
        let idx = parse_handle_index(handle, b'f')?;
        self.caller(caller)?.files.get(idx)
    }

    pub fn grant_folder(&mut self, caller: &str, folder: &Path, writable: bool) -> &str {
        let canonical = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        let slot = self.caller_slot(caller);
        let entry = &mut self.callers[slot];
        if let Some(&idx) = entry.folder_id_by_path.get(&canonical) {
            if writable && !entry.folders[idx].writable {
                entry.folders[idx].writable = true;
                self.version += 1;
            }
            return &entry.folders[idx].handle;
        }
        let idx = entry.folders.len();
        let handle = format!("d{}", idx + 1);
        let name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_owned();
        entry.folder_id_by_path.insert(canonical.clone(), idx);
        entry.folders.push(FolderGrant {
            handle,
            path: canonical,
            name,
            writable,
        });
        self.version += 1;
        &entry.folders[idx].handle
    }

    #[inline]
    pub fn granted_folder(&self, caller: &str, handle: &str) -> Option<&FolderGrant> {
        let idx = parse_handle_index(handle, b'd')?;
        self.caller(caller)?.folders.get(idx)
    }

    pub fn list_folders(&self, caller: &str) -> Vec<&FolderGrant> {
        let Some(entry) = self.caller(caller) else {
            return Vec::new();
        };
        let mut out: Vec<&FolderGrant> = entry.folders.iter().collect();
        out.sort_by(|a, b| a.handle.cmp(&b.handle));
        out
    }

    pub fn revoke_caller(&mut self, caller: &str) {
        if let Some(slot) = self.caller_ids.remove(caller) {
            self.callers[slot].active = false;
            self.callers[slot].files.clear();
            self.callers[slot].file_index = CompactIndex::default();
            self.callers[slot].folders.clear();
            self.callers[slot].folder_id_by_path.clear();
            self.version += 1;
        }
    }

    /// Resolves a relative file path inside a caller's granted folder, enforcing writability.
    pub fn resolve_in_folder(
        &self,
        caller: &str,
        folder_handle: &str,
        relative: &str,
        for_write: bool,
    ) -> Result<PathBuf, &'static str> {
        let grant = self
            .granted_folder(caller, folder_handle)
            .ok_or("not_granted")?;
        if for_write && !grant.writable {
            return Err("not_granted");
        }
        path_inside(&grant.path, relative).map_err(|_| "not_granted")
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
        let mut store = GrantStore::new();
        let handle = store.grant_folder("test.plugin", &data, true);
        assert_eq!(handle, "d1");
        let held = store.list_folders("test.plugin");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].name, "data");
        assert!(held[0].writable);

        let notes_dir = store
            .resolve_in_folder("test.plugin", "d1", "notes", false)
            .unwrap();
        let entries = folder_entries(&data, &notes_dir).unwrap();
        assert_eq!(
            entries.entries,
            vec![FolderEntry {
                name: "today.txt".into(),
                folder: false
            }]
        );

        let file_path = store
            .resolve_in_folder("test.plugin", "d1", "notes/today.txt", false)
            .unwrap();
        assert_eq!(std::fs::read_to_string(&file_path).unwrap(), "today");

        let new_file = store
            .resolve_in_folder("test.plugin", "d1", "new/later.txt", true)
            .unwrap();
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
        let (root, data, outside) = temp_tree("bounds");
        let mut store = GrantStore::new();
        store.grant_folder("test.plugin", &data, true);
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d1", "..", false),
            Err("not_granted")
        );
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d1", "../outside/secret.txt", false),
            Err("not_granted")
        );
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d1", "../outside/secret.txt", true),
            Err("not_granted")
        );
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d2", "notes/today.txt", false),
            Err("not_granted")
        );
        assert_eq!(
            store.resolve_in_folder("another.plugin", "d1", "", false),
            Err("not_granted")
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("secret.txt")).unwrap(),
            "secret"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_read_only_folder_refuses_writes() {
        let (root, data, _) = temp_tree("ro");
        let mut store = GrantStore::new();
        store.grant_folder("test.plugin", &data, false);
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d1", "notes/today.txt", true),
            Err("not_granted")
        );
        assert!(
            store
                .resolve_in_folder("test.plugin", "d1", "notes/today.txt", false)
                .is_ok()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn links_that_lead_outside_are_refused_for_list_read_and_write() {
        #[cfg(unix)]
        {
            let (root, data, outside) = temp_tree("links");
            std::os::unix::fs::symlink(&outside, data.join("door")).unwrap();
            std::os::unix::fs::symlink(outside.join("secret.txt"), data.join("key.txt")).unwrap();
            let mut store = GrantStore::new();
            store.grant_folder("test.plugin", &data, true);
            let entries = folder_entries(&data, &data).unwrap();
            assert_eq!(
                entries.entries,
                vec![FolderEntry {
                    name: "notes".into(),
                    folder: true
                }]
            );
            for (rel, write) in [
                ("door", false),
                ("key.txt", false),
                ("door/secret.txt", false),
                ("door/secret.txt", true),
                ("key.txt", true),
            ] {
                assert_eq!(
                    store.resolve_in_folder("test.plugin", "d1", rel, write),
                    Err("not_granted"),
                    "{rel}"
                );
            }
            assert_eq!(
                std::fs::read_to_string(outside.join("secret.txt")).unwrap(),
                "secret"
            );
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn revoking_ends_the_folder() {
        let (root, data, _) = temp_tree("revoke");
        let mut store = GrantStore::new();
        store.grant_folder("test.plugin", &data, true);
        store.revoke_caller("test.plugin");
        assert_eq!(
            store.resolve_in_folder("test.plugin", "d1", "", false),
            Err("not_granted")
        );
        assert!(store.list_folders("test.plugin").is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn regrant_returns_existing_handle_and_bumps_version_on_new_grant() {
        let mut store = GrantStore::new();
        let v0 = store.version();
        let h1 = store.grant_file("p", "/a/b.txt", false).to_owned();
        assert_eq!(store.version(), v0 + 1);
        assert_eq!(store.grant_file("p", "/a/b.txt", false), h1);
        assert_eq!(store.version(), v0 + 1);
        assert_eq!(store.granted_path("p", &h1).unwrap().path, "/a/b.txt");
    }
}
