use std::path::{Component, Path};

use hikari_subtitle::{SharedLine, StyleSlot, StyleValues, SubtitleFormat, style_raw_fields};

use crate::session::{DocumentSession, SubtitleDocument};
use crate::state::Selection;
use crate::store::ACTIVE_LINE_KEY;

const PROJECT_GARBAGE_ORDER: [&[u8]; 14] = [
    b"Automation Scripts",
    b"Export Filters",
    b"Export Encoding",
    b"Last Style Storage",
    b"Audio File",
    b"Video File",
    b"Timecodes File",
    b"Keyframes File",
    b"Video AR Mode",
    b"Video AR Value",
    b"Video Zoom Percent",
    b"Scroll Position",
    b"Active Line",
    b"Video Position",
];

/// One `[Aegisub Project Garbage]` key update (`None` removes the key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGarbageEdit {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

/// The keys `edits` change.
pub fn edited_keys(edits: &[ProjectGarbageEdit]) -> Vec<Vec<u8>> {
    edits.iter().map(|edit| edit.key.clone()).collect()
}

/// `QDir(folder).relativeFilePath(file)`: `None` when no relative path exists (another drive).
pub fn relative_file_path(folder: &Path, file: &Path) -> Option<String> {
    let folder = clean_components(folder);
    let file = clean_components(file);
    let root_len = |parts: &[Component<'_>]| {
        parts
            .iter()
            .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
            .count()
    };
    let (folder_root, file_root) = (root_len(&folder), root_len(&file));
    if folder_root == 0
        || folder[..folder_root].len() != file[..file_root].len()
        || !folder[..folder_root]
            .iter()
            .zip(&file[..file_root])
            .all(|(a, b)| same_component(a, b))
    {
        return None;
    }
    let common = folder[folder_root..]
        .iter()
        .zip(&file[file_root..])
        .take_while(|(a, b)| same_component(a, b))
        .count();
    let ups = folder.len() - folder_root - common;
    let mut parts: Vec<String> = vec!["..".to_owned(); ups];
    parts.extend(
        file[file_root + common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

/// `QDir::cleanPath`'s components: `.` dropped and `..` folded into its parent.
fn clean_components(path: &Path) -> Vec<Component<'_>> {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(parts.last(), Some(Component::Normal(_))) => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts
}

fn same_component(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// Styles and catalog name applied when creating a new untitled ASS document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFileStyles {
    pub catalog: Vec<u8>,
    pub styles: Vec<StyleValues>,
}

/// Formats a decimal using Aegisub's fixed six-fraction-digit representation.
pub fn aegisub_decimal(value: f64) -> Vec<u8> {
    format!("{value:.6}").into_bytes()
}

/// Applies `edits` to `saved` in Aegisub 3.2's canonical key order; a `None` value removes the key.
pub fn apply_project_garbage_edits(
    saved: &mut SubtitleDocument,
    mut edits: Vec<ProjectGarbageEdit>,
) {
    edits.sort_by_key(|edit| {
        PROJECT_GARBAGE_ORDER
            .iter()
            .position(|&k| k == edit.key.as_slice())
            .unwrap_or(PROJECT_GARBAGE_ORDER.len())
    });
    for edit in edits {
        match edit.value {
            Some(value) => {
                saved.set_project_garbage(&edit.key, value);
            }
            None => {
                saved.remove_project_garbage(&edit.key);
            }
        }
    }
}

/// Returns the `[Aegisub Project Garbage]` aspect-ratio edits for `shown` versus the video's `own` ratio.
pub fn aspect_garbage(shown: f64, own: f64) -> Vec<ProjectGarbageEdit> {
    if !shown.is_finite() || shown <= 0.0 || (shown - own).abs() < 1e-4 {
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: None,
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: None,
            },
        ]
    } else {
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: Some(b"4".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: Some(aegisub_decimal(shown)),
            },
        ]
    }
}

/// Computes the 0-based active line row to persist for an ASS session.
pub fn active_line_to_save(session: &DocumentSession) -> Option<Vec<u8>> {
    if session.parts().format != SubtitleFormat::Ass {
        return None;
    }
    let row = session
        .selection()
        .active
        .and_then(|id| session.document().row(id))
        .unwrap_or(0);
    Some(row.to_string().into_bytes())
}

/// Selects the row an ASS file's saved `Active Line` names (Project Garbage first, then Script Info), else the first
/// line.
pub fn select_saved_active_line(session: &mut DocumentSession) {
    let document = session.document();
    let saved = (document.parts().format == SubtitleFormat::Ass)
        .then(|| {
            document
                .project_garbage(ACTIVE_LINE_KEY)
                .or_else(|| document.script_info(ACTIVE_LINE_KEY).map(<[u8]>::to_vec))
        })
        .flatten()
        .and_then(|value| usize::try_from(leading_int(&value)).ok())
        .filter(|&row| row > 0);
    let line = saved
        .and_then(|row| document.lines().nth(row))
        .or_else(|| document.lines().next())
        .map(|line| line.id);
    if let Some(line) = line {
        session.set_selection(Selection::single(line));
    }
}

// MUST KILL: C atoi, as qt-final read saved view values.
fn leading_int(value: &[u8]) -> i64 {
    let value = value.trim_ascii_start();
    let (sign, digits) = match value.first() {
        Some(b'-') => (-1, &value[1..]),
        Some(b'+') => (1, &value[1..]),
        _ => (1, value),
    };
    digits
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .fold(0i64, |n, &c| {
            n.saturating_mul(10).saturating_add(i64::from(c - b'0'))
        })
        * sign
}

pub(crate) fn apply_new_file_styles(document: &mut SubtitleDocument, styles: &NewFileStyles) {
    let slots: Vec<StyleSlot> = styles
        .styles
        .iter()
        .map(|style| StyleSlot {
            from: None,
            fields: Some(style_raw_fields(style)),
        })
        .collect();
    document.rearrange_styles(&slots);
    document.set_script_info(b"Last Style Storage", styles.catalog.clone());
    if !styles.styles.iter().any(|s| s.name == b"Default") {
        let first_name: hikari_subtitle::SharedBytes = styles.styles[0].name.as_slice().into();
        document.update_lines(|line| {
            let mut next = (**line).clone();
            next.style = first_name.clone();
            Some(SharedLine::new(next))
        });
    }
}
