use crate::skill_check::{SkillCheck, SkillProblem, check_skill};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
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
            Self::Mine => "mine",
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
    fn read(&self, project: &Path, skill: &str, file: &str, at_most: usize) -> Option<String>;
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

fn read_at_most(path: &Path, at_most: usize) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut chunk = [0u8; 4096];
    let first_want = chunk.len().min(at_most);
    let first_n = file.read(&mut chunk[..first_want]).ok()?;
    if first_n < first_want || first_n == at_most {
        return String::from_utf8(chunk[..first_n].to_vec()).ok();
    }
    let mut out = Vec::with_capacity(at_most.min(8192));
    out.extend_from_slice(&chunk[..first_n]);
    while out.len() < at_most {
        let want = chunk.len().min(at_most - out.len());
        let n = file.read(&mut chunk[..want]).ok()?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
        if n < want {
            break;
        }
    }
    String::from_utf8(out).ok()
}

fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_dir())
}

fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
}

fn valid_skill_dir(dir: &Path) -> bool {
    real_dir(dir) && real_file(&dir.join(SKILL_FILE))
}

fn split_skill_file(file: &str) -> Option<Vec<&str>> {
    if file.is_empty() {
        return None;
    }
    let mut segments = Vec::with_capacity(MAX_SKILL_DEPTH);
    for part in file.split('/') {
        if part.is_empty() || part.starts_with('.') || part.contains(['\\', '\0']) {
            return None;
        }
        segments.push(part);
        if segments.len() > MAX_SKILL_DEPTH {
            return None;
        }
    }
    Some(segments)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    File,
    Dir,
}

fn read_sorted_entries(dir: &Path) -> Vec<(String, PathBuf, EntryKind)> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let kind = if ft.is_file() {
            EntryKind::File
        } else if ft.is_dir() {
            EntryKind::Dir
        } else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        out.push((name, entry.path(), kind));
    }
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out
}

fn collect_files(dir: &Path, prefix: &str, depth: usize, files: &mut Vec<String>) {
    for (name, path, kind) in read_sorted_entries(dir) {
        if files.len() >= MAX_SKILL_FILES {
            return;
        }
        if depth == 0 && name == SKILL_FILE {
            continue;
        }
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match kind {
            EntryKind::File => files.push(rel),
            EntryKind::Dir if depth + 1 < MAX_SKILL_DEPTH => {
                collect_files(&path, &rel, depth + 1, files);
            }
            EntryKind::Dir => {}
        }
    }
}

fn count_files(dir: &Path, depth: usize) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0usize;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if entry
            .file_name()
            .to_str()
            .is_none_or(|n| n.starts_with('.'))
        {
            continue;
        }
        if ft.is_file() {
            count += 1;
        } else if ft.is_dir() && depth + 1 < MAX_SKILL_DEPTH {
            count += count_files(&entry.path(), depth + 1);
        }
    }
    count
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
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if entry
            .file_name()
            .to_str()
            .is_none_or(|n| n.starts_with('.'))
        {
            continue;
        }
        if ft.is_file() {
            *before += 1;
        } else if ft.is_dir() && depth + 1 < MAX_SKILL_DEPTH {
            count_subtree_before(&entry.path(), depth + 1, before);
        }
    }
}

fn listed_within_cap(dir: &Path, segments: &[&str], depth: usize, before: &mut usize) -> bool {
    const OTHER_CAP: usize = MAX_SKILL_FILES - 1;
    let target = segments[depth];
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    let mut target_kind: Option<(PathBuf, EntryKind)> = None;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else {
            continue;
        };
        if name.starts_with('.') || (depth == 0 && name == SKILL_FILE) {
            continue;
        }
        let kind = if ft.is_file() {
            EntryKind::File
        } else if ft.is_dir() {
            EntryKind::Dir
        } else {
            continue;
        };
        if name < target {
            match kind {
                EntryKind::File => {
                    *before += 1;
                    if *before >= OTHER_CAP {
                        return false;
                    }
                }
                EntryKind::Dir if depth + 1 < MAX_SKILL_DEPTH => {
                    count_subtree_before(&entry.path(), depth + 1, before);
                    if *before >= OTHER_CAP {
                        return false;
                    }
                }
                EntryKind::Dir => {}
            }
        } else if name == target {
            target_kind = Some((entry.path(), kind));
        }
    }
    let Some((path, kind)) = target_kind else {
        return false;
    };
    if depth + 1 == segments.len() {
        kind == EntryKind::File && *before < OTHER_CAP
    } else {
        kind == EntryKind::Dir && listed_within_cap(&path, segments, depth + 1, before)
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

    fn load_folder(&self, name: String, dir: &Path) -> Option<SkillFolder> {
        if !is_skill_name(&name) || !valid_skill_dir(dir) {
            return None;
        }
        let mut files = Vec::with_capacity(16);
        files.push(SKILL_FILE.to_owned());
        collect_files(dir, "", 0, &mut files);
        files.sort_unstable();
        Some(SkillFolder {
            name,
            files,
            origin: self.origin,
        })
    }

    pub fn skills(&self) -> Vec<SkillFolder> {
        let mut found = Vec::new();
        for (name, path, kind) in read_sorted_entries(&self.root) {
            if found.len() >= MAX_SKILLS {
                break;
            }
            if kind == EntryKind::Dir
                && let Some(skill) = self.load_folder(name, &path)
            {
                found.push(skill);
            }
        }
        found
    }

    pub fn offers(&self, skill: &str) -> bool {
        let Some(text) = self.read(skill, SKILL_FILE, MAX_SKILL_MD_BYTES + 1) else {
            return false;
        };
        text.len() <= MAX_SKILL_MD_BYTES && check_skill(skill, &text).problem == SkillProblem::None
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
            } else if let Some(skill) = self.load_folder(name.clone(), &path) {
                let text = read_at_most(&path.join(SKILL_FILE), MAX_SKILL_MD_BYTES + 1);
                report.check = match text {
                    Some(t) if t.len() <= MAX_SKILL_MD_BYTES => check_skill(&name, &t),
                    _ => SkillCheck {
                        problem: SkillProblem::NotText,
                        ..Default::default()
                    },
                };
                report.files = skill.files.len();
                report.found = count_files(&path, 0);
                offered += 1;
            } else {
                report.check.problem = SkillProblem::NoSkillFile;
            }
            out.push(report);
        }
        out
    }

    pub fn read(&self, skill: &str, file: &str, at_most: usize) -> Option<String> {
        if !is_skill_name(skill) {
            return None;
        }
        let dir = self.root.join(skill);
        if !valid_skill_dir(&dir) {
            return None;
        }
        if file == SKILL_FILE {
            return read_at_most(&dir.join(SKILL_FILE), at_most);
        }
        let segments = split_skill_file(file)?;
        let mut target = dir.clone();
        for (i, seg) in segments.iter().enumerate() {
            target.push(seg);
            let meta = fs::symlink_metadata(&target).ok()?;
            if meta.file_type().is_symlink() {
                return None;
            }
            let is_last = i + 1 == segments.len();
            if is_last {
                if !meta.is_file() {
                    return None;
                }
            } else if !meta.is_dir() {
                return None;
            }
        }
        let mut before = 0usize;
        if !listed_within_cap(&dir, &segments, 0, &mut before) {
            return None;
        }
        read_at_most(&target, at_most)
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

    fn read(&self, project: &Path, skill: &str, file: &str, at_most: usize) -> Option<String> {
        if let Some(proj) = self.project_skills(project)
            && proj.offers(skill)
        {
            return proj.read(skill, file, at_most);
        }
        self.mine.read(skill, file, at_most)
    }
}
