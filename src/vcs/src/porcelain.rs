use crate::types::{BranchStatus, FileStatus, FileStatusKind, RepoStatus};

/// Decodes UTF-8 or UTF-16 (LE/BE with BOM) text bytes into UTF-8 without a leading BOM.
///
/// Returns `None` for binary data (NUL byte without a UTF-16 BOM) or invalid UTF-8/UTF-16 sequences.
pub fn decode_text_bytes(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (chunks, remainder) = rest.as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let units: Vec<u16> = chunks.iter().map(|&c| u16::from_le_bytes(c)).collect();
        let text = String::from_utf16(&units).ok()?;
        return Some(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (chunks, remainder) = rest.as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let units: Vec<u16> = chunks.iter().map(|&c| u16::from_be_bytes(c)).collect();
        let text = String::from_utf16(&units).ok()?;
        return Some(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned());
    }
    if bytes.contains(&0) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    Some(text.strip_prefix('\u{FEFF}').unwrap_or(text).to_owned())
}

/// Parses `git status --porcelain=v2 --branch -z` output into [`RepoStatus`].
pub fn parse_porcelain_v2_z(bytes: &[u8]) -> RepoStatus {
    let mut branch = BranchStatus::default();
    let mut entries = Vec::new();
    let records: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut i = 0usize;

    while i < records.len() {
        let rec = records[i];
        i += 1;
        if rec.is_empty() {
            continue;
        }
        let Ok(line) = std::str::from_utf8(rec) else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("# ") {
            if let Some(oid) = rest.strip_prefix("branch.oid ") {
                branch.oid = (oid != "(initial)").then(|| oid.to_owned());
            } else if let Some(head) = rest.strip_prefix("branch.head ") {
                branch.head = (head != "(detached)").then(|| head.to_owned());
            } else if let Some(up) = rest.strip_prefix("branch.upstream ") {
                branch.upstream = Some(up.to_owned());
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                let mut parts = ab.split_whitespace();
                if let Some(a) = parts.next().and_then(|s| s.strip_prefix('+')) {
                    branch.ahead = a.parse().unwrap_or(0);
                }
                if let Some(b) = parts.next().and_then(|s| s.strip_prefix('-')) {
                    branch.behind = b.parse().unwrap_or(0);
                }
            }
            continue;
        }

        let mut chars = line.chars();
        let Some(tag) = chars.next() else {
            continue;
        };
        match tag {
            '1' => {
                // `1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>`
                let Some((xy, path)) = parse_n_fields_then_rest(line, 8) else {
                    continue;
                };
                let (x, y) = split_xy(xy);
                entries.push(FileStatus {
                    kind: FileStatusKind::Ordinary,
                    index_status: x,
                    worktree_status: y,
                    path: path.to_owned(),
                    orig_path: None,
                    score: None,
                    is_submodule: has_submodule_in_index(line),
                });
            }
            '2' => {
                // `2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\0<origPath>\0`
                let Some((xy, score_field, path)) = parse_rename_fields(line) else {
                    continue;
                };
                let orig_path = records
                    .get(i)
                    .and_then(|r| std::str::from_utf8(r).ok())
                    .map(str::to_owned);
                if i < records.len() {
                    i += 1;
                }
                let (x, y) = split_xy(xy);
                let kind = if score_field.starts_with('C') {
                    FileStatusKind::Copied
                } else {
                    FileStatusKind::Renamed
                };
                let score = score_field.get(1..).and_then(|s| s.parse::<u32>().ok());
                entries.push(FileStatus {
                    kind,
                    index_status: x,
                    worktree_status: y,
                    path: path.to_owned(),
                    orig_path,
                    score,
                    is_submodule: has_submodule_in_index(line),
                });
            }
            'u' => {
                // `u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>`
                let Some((xy, path)) = parse_n_fields_then_rest(line, 10) else {
                    continue;
                };
                let (x, y) = split_xy(xy);
                entries.push(FileStatus {
                    kind: FileStatusKind::Unmerged,
                    index_status: x,
                    worktree_status: y,
                    path: path.to_owned(),
                    orig_path: None,
                    score: None,
                    is_submodule: false,
                });
            }
            '?' => {
                if let Some(path) = line.strip_prefix("? ") {
                    entries.push(FileStatus {
                        kind: FileStatusKind::Untracked,
                        index_status: '?',
                        worktree_status: '?',
                        path: path.to_owned(),
                        orig_path: None,
                        score: None,
                        is_submodule: false,
                    });
                }
            }
            '!' => {
                if let Some(path) = line.strip_prefix("! ") {
                    entries.push(FileStatus {
                        kind: FileStatusKind::Ignored,
                        index_status: '!',
                        worktree_status: '!',
                        path: path.to_owned(),
                        orig_path: None,
                        score: None,
                        is_submodule: false,
                    });
                }
            }
            _ => {}
        }
    }

    RepoStatus { branch, entries }
}

fn split_xy(xy: &str) -> (char, char) {
    let mut cs = xy.chars();
    (cs.next().unwrap_or('.'), cs.next().unwrap_or('.'))
}

/// Reads `<mI>` of an entry that begins with `1` or `2`.
fn has_submodule_in_index(line: &str) -> bool {
    const SUBMODULE: &str = "160000";
    line.split(' ').nth(4) == Some(SUBMODULE)
}

fn parse_n_fields_then_rest(line: &str, prefix_fields: usize) -> Option<(&str, &str)> {
    let mut parts = line.splitn(prefix_fields + 1, ' ');
    let _tag = parts.next()?;
    let xy = parts.next()?;
    for _ in 2..prefix_fields {
        let _ = parts.next()?;
    }
    let rest = parts.next()?;
    Some((xy, rest))
}

fn parse_rename_fields(line: &str) -> Option<(&str, &str, &str)> {
    let mut parts = line.splitn(10, ' ');
    let _tag = parts.next()?;
    let xy = parts.next()?;
    for _ in 2..8 {
        let _ = parts.next()?;
    }
    let score_field = parts.next()?;
    let path = parts.next()?;
    Some((xy, score_field, path))
}
