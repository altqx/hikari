use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::associated_files::is_video_extension;

/// Default glob exclusions applied in the workspace explorer.
pub const DEFAULT_EXCLUDES: &[&str] = &["*.lwi", "*.ffindex"];

const SUBTITLE_EXTENSIONS: &[&str] = &["hss", "ass", "ssa", "srt", "sub", "txt", "mpl"];
const AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "w64", "flac", "ac3", "eac3", "aac", "ogg", "opus", "mp3", "m4a", "mka", "dts",
];
const FONT_EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "pfb"];

/// File kind inferred by name and extension in the workspace explorer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileKind {
    Subtitles,
    Video,
    Audio,
    Keyframes,
    Timecodes,
    Fonts,
    Chapters,
    Other,
}

/// Visibility filter for files and folders in the workspace explorer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerFilter {
    pub excludes: Vec<String>,
    pub all_files: bool,
}

impl Default for ExplorerFilter {
    fn default() -> Self {
        Self {
            excludes: DEFAULT_EXCLUDES.iter().map(|s| (*s).to_owned()).collect(),
            all_files: false,
        }
    }
}

/// Group of related files in one explorer folder, keyed by a lead subtitle or video file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerGroup {
    pub lead: usize,
    pub members: Vec<usize>,
}

fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot + 1..],
        _ => "",
    }
}

fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) => &name[..dot],
        None => name,
    }
}

fn is_internal_hidden(name: &str) -> bool {
    name == ".git" || name.eq_ignore_ascii_case(".DS_Store") || name.starts_with("._")
}

fn is_visible_dotfile(name: &str) -> bool {
    name.starts_with('.') && name != "." && name != ".." && !is_internal_hidden(name)
}

fn joins_by_underscore(kind: FileKind) -> bool {
    matches!(
        kind,
        FileKind::Keyframes | FileKind::Timecodes | FileKind::Chapters
    )
}

fn char_matches_set(mut set: &[char], c: char) -> bool {
    let negated = matches!(set.first(), Some('!' | '^'));
    if negated {
        set = &set[1..];
    }
    let lc = c.to_ascii_lowercase();
    let mut found = false;
    let mut i = 0;
    while i < set.len() {
        if i + 2 < set.len() && set[i + 1] == '-' {
            let lo = set[i].to_ascii_lowercase();
            let hi = set[i + 2].to_ascii_lowercase();
            if lc >= lo && lc <= hi {
                found = true;
            }
            i += 3;
        } else {
            if lc == set[i].to_ascii_lowercase() {
                found = true;
            }
            i += 1;
        }
    }
    found != negated
}

enum GlobAtom<'a> {
    Star,
    DoubleStar,
    DoubleStarSlash,
    AnyChar,
    CharSet(&'a [char]),
    Literal(char),
}

fn parse_glob_atoms(pattern: &[char]) -> Vec<GlobAtom<'_>> {
    let mut atoms = Vec::with_capacity(pattern.len());
    let mut i = 0;
    while i < pattern.len() {
        let p = pattern[i];
        if p == '*' {
            if pattern[i..].starts_with(&['*', '*', '/']) {
                atoms.push(GlobAtom::DoubleStarSlash);
                i += 3;
            } else if pattern[i..].starts_with(&['*', '*']) {
                atoms.push(GlobAtom::DoubleStar);
                i += 2;
            } else {
                atoms.push(GlobAtom::Star);
                i += 1;
            }
        } else if p == '?' {
            atoms.push(GlobAtom::AnyChar);
            i += 1;
        } else if p == '[' {
            let close = pattern
                .get(i + 2..)
                .and_then(|tail| tail.iter().position(|&c| c == ']'))
                .map(|pos| i + 2 + pos);
            match close {
                Some(close) => {
                    atoms.push(GlobAtom::CharSet(&pattern[i + 1..close]));
                    i = close + 1;
                }
                None => {
                    atoms.push(GlobAtom::Literal('['));
                    i += 1;
                }
            }
        } else {
            atoms.push(GlobAtom::Literal(p));
            i += 1;
        }
    }
    atoms
}

fn match_glob(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let atoms = parse_glob_atoms(&pattern);
    let t_len = text.len();
    let mut next = vec![false; t_len + 1];
    let mut curr = vec![false; t_len + 1];
    next[t_len] = true;

    for atom in atoms.iter().rev() {
        curr.fill(false);
        match *atom {
            GlobAtom::Star => {
                let mut seg_match = false;
                for j in (0..=t_len).rev() {
                    if j < t_len && text[j] == '/' {
                        seg_match = false;
                    }
                    if next[j] {
                        seg_match = true;
                    }
                    curr[j] = seg_match;
                }
            }
            GlobAtom::DoubleStar => {
                let mut any_match = false;
                for j in (0..=t_len).rev() {
                    if next[j] {
                        any_match = true;
                    }
                    curr[j] = any_match;
                }
            }
            GlobAtom::DoubleStarSlash => {
                let mut slash_match = false;
                for j in (0..=t_len).rev() {
                    if j < t_len && text[j] == '/' && next[j + 1] {
                        slash_match = true;
                    }
                    curr[j] = next[j] || slash_match;
                }
            }
            GlobAtom::AnyChar => {
                for j in 0..t_len {
                    curr[j] = text[j] != '/' && next[j + 1];
                }
            }
            GlobAtom::CharSet(set) => {
                for j in 0..t_len {
                    curr[j] = text[j] != '/' && char_matches_set(set, text[j]) && next[j + 1];
                }
            }
            GlobAtom::Literal(c) => {
                for j in 0..t_len {
                    curr[j] = c.eq_ignore_ascii_case(&text[j]) && next[j + 1];
                }
            }
        }
        std::mem::swap(&mut next, &mut curr);
    }
    next[0]
}

/// Classifies a filename by extension and conventional `.txt`/`.log`/`.xml` hints.
pub fn classify(name: &str) -> FileKind {
    let ext = extension(name).to_ascii_lowercase();
    let base = stem(name).to_ascii_lowercase();
    if ext == "pass"
        || ext == "stats"
        || ((ext == "txt" || ext == "log") && base.contains("keyframe"))
    {
        return FileKind::Keyframes;
    }
    if ext == "txt" && (base.contains("timecode") || base.ends_with("_tc") || base.ends_with(".tc"))
    {
        return FileKind::Timecodes;
    }
    if (ext == "xml" || ext == "txt") && base.contains("chapter") {
        return FileKind::Chapters;
    }
    if SUBTITLE_EXTENSIONS.contains(&ext.as_str()) {
        return FileKind::Subtitles;
    }
    if is_video_extension(&ext) {
        return FileKind::Video;
    }
    if AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return FileKind::Audio;
    }
    if FONT_EXTENSIONS.contains(&ext.as_str()) {
        return FileKind::Fonts;
    }
    FileKind::Other
}

/// Returns whether opening this file kind attaches media to the active document.
pub fn opens_as_media(kind: FileKind) -> bool {
    matches!(
        kind,
        FileKind::Video | FileKind::Audio | FileKind::Keyframes | FileKind::Timecodes
    )
}

/// Compares names in natural order: ASCII case-insensitive with numeric runs ordered by value.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0;
    let mut j = 0;
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let a_start = i;
            let b_start = j;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let mut x = &ab[a_start..i];
            let mut y = &bb[b_start..j];
            while x.len() > 1 && x[0] == b'0' {
                x = &x[1..];
            }
            while y.len() > 1 && y[0] == b'0' {
                y = &y[1..];
            }
            match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                Ordering::Equal => continue,
                ord => return ord,
            }
        }
        let x = ab[i].to_ascii_lowercase();
        let y = bb[j].to_ascii_lowercase();
        match x.cmp(&y) {
            Ordering::Equal => {
                i += 1;
                j += 1;
            }
            ord => return ord,
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j)).then_with(|| a.cmp(b))
}

/// Returns whether `a` sorts before `b` in natural explorer order.
pub fn natural_less(a: &str, b: &str) -> bool {
    natural_cmp(a, b) == Ordering::Less
}

/// Matches an explorer glob against a file name or `/`-separated relative path.
pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern = pattern.strip_prefix('/').unwrap_or(pattern);
    !pattern.is_empty() && match_glob(pattern, text)
}

/// Returns whether any exclude glob in `filter` matches `name` or `relative`.
pub fn is_excluded(filter: &ExplorerFilter, relative: &str, name: &str) -> bool {
    filter.excludes.iter().any(|pattern| {
        let target = if pattern.contains('/') {
            relative
        } else {
            name
        };
        glob_matches(pattern, target)
    })
}

/// Returns whether a file entry is visible under `filter`.
pub fn file_shown(filter: &ExplorerFilter, relative: &str, name: &str, hidden: bool) -> bool {
    if is_excluded(filter, relative, name) {
        return false;
    }
    if !filter.all_files && (hidden || is_internal_hidden(name)) {
        return false;
    }
    filter.all_files
        || classify(name) != FileKind::Other
        || is_visible_dotfile(name)
        || relative.starts_with(".hikari/")
}

/// Returns whether a folder entry is visible under `filter`.
pub fn folder_shown(filter: &ExplorerFilter, relative: &str, name: &str, hidden: bool) -> bool {
    if is_excluded(filter, relative, name) {
        return false;
    }
    if !filter.all_files && (hidden || is_internal_hidden(name)) {
        return false;
    }
    true
}

/// Groups sorted folder filenames around matching subtitle or video stems.
pub fn group_by_name<S: AsRef<str>>(names: &[S]) -> Vec<ExplorerGroup> {
    let mut kinds = Vec::with_capacity(names.len());
    let mut stems = Vec::new();
    for name in names {
        let name = name.as_ref();
        let kind = classify(name);
        kinds.push(kind);
        if matches!(kind, FileKind::Video | FileKind::Subtitles) {
            stems.push(stem(name));
        }
    }
    stems.sort_unstable_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));

    let mut by_stem: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, name) in names.iter().enumerate() {
        let name = name.as_ref();
        for &s in &stems {
            if name.len() <= s.len() + 1 || !name.starts_with(s) {
                continue;
            }
            let after = name.as_bytes()[s.len()];
            if after == b'.' || (after == b'_' && joins_by_underscore(kinds[i])) {
                by_stem.entry(s).or_default().push(i);
                break;
            }
        }
    }

    let mut groups = Vec::new();
    for files in by_stem.into_values() {
        if files.len() < 2 {
            continue;
        }
        let first_of = |target: FileKind| files.iter().copied().find(|&i| kinds[i] == target);
        let Some(lead) = first_of(FileKind::Subtitles).or_else(|| first_of(FileKind::Video)) else {
            continue;
        };
        let members = files.into_iter().filter(|&i| i != lead).collect();
        groups.push(ExplorerGroup { lead, members });
    }
    groups.sort_unstable_by_key(|group| group.lead);
    groups
}
