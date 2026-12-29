use crate::file_ops::read_regular_file_prefix;
use crate::skill_check::{SkillCheck, SkillProblem, check_skill};
use std::collections::HashSet;
use std::fs::{self, DirEntry, FileType};
use std::path::{Path, PathBuf};

pub const SKILL_FILE: &str = "SKILL.md";
pub const MAX_SKILLS: usize = 100;
pub const MAX_SKILL_FILES: usize = 100;
pub const MAX_SKILL_DEPTH: usize = 4;
pub const MAX_SKILL_MD_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkillOrigin {
    #[default]
    Mine,
    Project,
}

impl SkillOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mine => "yours",
            Self::Project => "project",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillFolder {
    pub name: String,
    pub files: Vec<String>,
    pub origin: SkillOrigin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillReport {
    pub folder: String,
    pub origin: SkillOrigin,
    pub check: SkillCheck,
    pub files: usize,
    pub found: usize,
}

pub trait SkillHost: Send + Sync {
    fn skills(&self, project: &Path) -> Vec<SkillFolder>;
    fn read(&self, project: &Path, skill: &str, file: &str, at_most: usize) -> Option<Vec<u8>>;
}

/// Validates an Agent Skills folder name (`1..=64` of `a-z`/`0-9` separated by single `-`).
pub fn is_skill_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
        return false;
    }
    let mut prev = 0u8;
    for &b in bytes {
        let allowed = b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        if !allowed || (b == b'-' && prev == b'-') {
            return false;
        }
        prev = b;
    }
    true
}

fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
}

fn split_skill_file(file: &str) -> Option<([&str; MAX_SKILL_DEPTH], usize)> {
    if file.is_empty() {
        return None;
    }
    let mut segments = [""; MAX_SKILL_DEPTH];
    let mut len = 0usize;
    for part in file.split('/') {
        if part.is_empty()
            || part.starts_with('.')
            || part.contains(['\\', '\0'])
            || len == MAX_SKILL_DEPTH
        {
            return None;
        }
        segments[len] = part;
        len += 1;
    }
    Some((segments, len))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Dir,
}

fn visible_entry(entry: &DirEntry) -> Option<(String, FileType)> {
    let file_type = entry.file_type().ok()?;
    if file_type.is_symlink() {
        return None;
    }
    let name = entry.file_name().into_string().ok()?;
    (!name.starts_with('.')).then_some((name, file_type))
}

fn read_sorted_entries(dir: &Path) -> Vec<(String, PathBuf, EntryKind)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let Some((name, ft)) = visible_entry(&entry) else {
            continue;
        };
        let kind = if ft.is_file() {
            EntryKind::File
        } else if ft.is_dir() {
            EntryKind::Dir
        } else {
            continue;
        };
        out.push((name, entry.path(), kind));
    }
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out
}

fn collect_files_fast(dir: &Path, prefix: &str, depth: usize, files: &mut Vec<String>) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    let mut has_skill_md = false;
    let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let Some((name, ft)) = visible_entry(&entry) else {
            continue;
        };
        if ft.is_file() {
            if depth == 0 && name == SKILL_FILE {
                has_skill_md = true;
                continue;
            }
            if prefix.is_empty() {
                files.push(name);
            } else {
                let mut rel = String::with_capacity(prefix.len() + 1 + name.len());
                rel.push_str(prefix);
                rel.push('/');
                rel.push_str(&name);
                files.push(rel);
            }
        } else if ft.is_dir() && depth + 1 < MAX_SKILL_DEPTH {
            let rel = if prefix.is_empty() {
                name
            } else {
                let mut rel = String::with_capacity(prefix.len() + 1 + name.len());
                rel.push_str(prefix);
                rel.push('/');
                rel.push_str(&name);
                rel
            };
            subdirs.push((rel, entry.path()));
        }
    }
    if depth == 0 && !has_skill_md {
        return false;
    }
    for (rel, path) in subdirs {
        collect_files_fast(&path, &rel, depth + 1, files);
    }
    true
}

fn count_subtree_before(dir: &Path, depth: usize, before: &mut usize) {
    const OTHER_CAP: usize = MAX_SKILL_FILES - 1;
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        if *before >= OTHER_CAP {
            return;
        }
        let Some((_, ft)) = visible_entry(&entry) else {
            continue;
        };
        if ft.is_file() {
            *before += 1;
        } else if ft.is_dir() && depth + 1 < MAX_SKILL_DEPTH {
            count_subtree_before(&entry.path(), depth + 1, before);
        }
    }
}

fn path_order(name: &str, kind: EntryKind) -> impl Iterator<Item = u8> + '_ {
    name.bytes().chain((kind == EntryKind::Dir).then_some(b'/'))
}

fn listed_within_cap(
    dir: &mut PathBuf,
    segments: &[&str],
    depth: usize,
    before: &mut usize,
) -> bool {
    const OTHER_CAP: usize = MAX_SKILL_FILES - 1;
    let target = segments[depth];
    let target_kind_wanted = if depth + 1 == segments.len() {
        EntryKind::File
    } else {
        EntryKind::Dir
    };
    let Ok(rd) = fs::read_dir(&*dir) else {
        return false;
    };
    let mut target_kind: Option<EntryKind> = None;
    let mut has_skill_md = depth > 0;
    for entry in rd.flatten() {
        let Some((name, ft)) = visible_entry(&entry) else {
            continue;
        };
        if depth == 0 && name == SKILL_FILE {
            if ft.is_file() {
                has_skill_md = true;
            }
            continue;
        }
        let kind = if ft.is_file() {
            EntryKind::File
        } else if ft.is_dir() {
            EntryKind::Dir
        } else {
            continue;
        };
        if name == target {
            target_kind = Some(kind);
        } else if path_order(&name, kind).lt(path_order(target, target_kind_wanted)) {
            match kind {
                EntryKind::File => {
                    *before += 1;
                    if *before >= OTHER_CAP {
                        return false;
                    }
                }
                EntryKind::Dir if depth + 1 < MAX_SKILL_DEPTH => {
                    dir.push(&name);
                    count_subtree_before(dir, depth + 1, before);
                    dir.pop();
                    if *before >= OTHER_CAP {
                        return false;
                    }
                }
                EntryKind::Dir => {}
            }
        }
    }
    if !has_skill_md || target_kind != Some(target_kind_wanted) {
        return false;
    }
    dir.push(target);
    match target_kind_wanted {
        EntryKind::File => *before < OTHER_CAP,
        EntryKind::Dir => listed_within_cap(dir, segments, depth + 1, before),
    }
}

#[derive(Clone, Debug)]
pub struct FolderSkills {
    root: PathBuf,
    origin: SkillOrigin,
}

impl FolderSkills {
    pub fn new(root: PathBuf, origin: SkillOrigin) -> Self {
        Self { root, origin }
    }

    fn load_folder(&self, name: String, dir: &Path) -> Option<(SkillFolder, usize)> {
        if !is_skill_name(&name) {
            return None;
        }
        let mut others = Vec::with_capacity(64);
        if !collect_files_fast(dir, "", 0, &mut others) {
            return None;
        }
        let found = others.len() + 1;
        others.sort_unstable();
        others.truncate(MAX_SKILL_FILES - 1);
        let pos = others
            .binary_search_by(|s| s.as_str().cmp(SKILL_FILE))
            .unwrap_or_else(|i| i);
        others.insert(pos, SKILL_FILE.to_owned());
        let skill = SkillFolder {
            name,
            files: others,
            origin: self.origin,
        };
        Some((skill, found))
    }

    pub fn skills(&self) -> Vec<SkillFolder> {
        let mut found = Vec::new();
        for (name, path, kind) in read_sorted_entries(&self.root) {
            if found.len() >= MAX_SKILLS {
                break;
            }
            if kind == EntryKind::Dir
                && let Some((skill, _)) = self.load_folder(name, &path)
            {
                found.push(skill);
            }
        }
        found
    }

    fn offered_skill_md(&self, skill: &str) -> Option<Vec<u8>> {
        let skill_md = self.read(skill, SKILL_FILE, MAX_SKILL_MD_BYTES + 1)?;
        let is_offered = skill_md.len() <= MAX_SKILL_MD_BYTES
            && std::str::from_utf8(&skill_md)
                .is_ok_and(|text| check_skill(skill, text).problem == SkillProblem::None);
        is_offered.then_some(skill_md)
    }

    pub fn report(&self) -> Vec<SkillReport> {
        let mut out = Vec::new();
        let mut offered = 0usize;
        for (name, path, kind) in read_sorted_entries(&self.root) {
            if offered >= MAX_SKILLS {
                break;
            }
            if kind != EntryKind::Dir {
                continue;
            }
            let mut report = SkillReport {
                folder: name.clone(),
                origin: self.origin,
                check: SkillCheck::default(),
                files: 0,
                found: 0,
            };
            if !is_skill_name(&name) {
                report.check.problem = SkillProblem::NotASkillName;
            } else if let Some((skill, found)) = self.load_folder(name.clone(), &path) {
                let text = read_regular_file_prefix(&path.join(SKILL_FILE), MAX_SKILL_MD_BYTES + 1)
                    .ok()
                    .and_then(|bytes| String::from_utf8(bytes).ok());
                report.check = match text {
                    Some(t) if t.len() <= MAX_SKILL_MD_BYTES => check_skill(&name, &t),
                    _ => SkillCheck {
                        problem: SkillProblem::NotText,
                        ..Default::default()
                    },
                };
                report.files = skill.files.len();
                report.found = found;
                offered += 1;
            } else {
                report.check.problem = SkillProblem::NoSkillFile;
            }
            out.push(report);
        }
        out
    }

    pub fn read(&self, skill: &str, file: &str, at_most: usize) -> Option<Vec<u8>> {
        if !is_skill_name(skill) {
            return None;
        }
        let mut dir =
            PathBuf::with_capacity(self.root.as_os_str().len() + 2 + skill.len() + file.len());
        dir.push(&self.root);
        dir.push(skill);
        if !real_dir(&dir) {
            return None;
        }
        if file == SKILL_FILE {
            dir.push(SKILL_FILE);
            return read_regular_file_prefix(&dir, at_most).ok();
        }
        let (segments, seg_len) = split_skill_file(file)?;
        let mut before = 0usize;
        if !listed_within_cap(&mut dir, &segments[..seg_len], 0, &mut before) {
            return None;
        }
        read_regular_file_prefix(&dir, at_most).ok()
    }
}

#[derive(Clone, Debug)]
pub struct SkillTiers {
    mine: FolderSkills,
}

impl SkillTiers {
    pub fn new(user_root: PathBuf) -> Self {
        Self {
            mine: FolderSkills::new(user_root, SkillOrigin::Mine),
        }
    }

    pub fn project_folder(project: &Path) -> PathBuf {
        project.join(".hikari").join("skills")
    }

    fn project_skills(&self, project: &Path) -> Option<FolderSkills> {
        if project.as_os_str().is_empty() {
            return None;
        }
        let hikari = project.join(".hikari");
        if !real_dir(&hikari) {
            return None;
        }
        let skills_dir = hikari.join("skills");
        if !real_dir(&skills_dir) {
            return None;
        }
        Some(FolderSkills::new(skills_dir, SkillOrigin::Project))
    }

    pub fn report(&self, project: &Path) -> Vec<SkillReport> {
        let mut out = Vec::new();
        if let Some(proj) = self.project_skills(project) {
            out.extend(proj.report());
        }
        out.extend(self.mine.report());
        out
    }
}

impl SkillHost for SkillTiers {
    fn skills(&self, project: &Path) -> Vec<SkillFolder> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Some(proj) = self.project_skills(project) {
            for s in proj.skills() {
                if seen.insert(s.name.clone()) {
                    out.push(s);
                }
            }
        }
        for s in self.mine.skills() {
            if out.len() >= MAX_SKILLS {
                break;
            }
            if seen.insert(s.name.clone()) {
                out.push(s);
            }
        }
        out
    }

    fn read(&self, project: &Path, skill: &str, file: &str, at_most: usize) -> Option<Vec<u8>> {
        if let Some(project) = self.project_skills(project)
            && let Some(mut skill_md) = project.offered_skill_md(skill)
        {
            if file == SKILL_FILE {
                skill_md.truncate(at_most);
                return Some(skill_md);
            }
            return project.read(skill, file, at_most);
        }
        self.mine.read(skill, file, at_most)
    }
}
