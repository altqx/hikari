use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_document::document_files::{ProjectGarbageEdit, aegisub_decimal, aspect_garbage};
use hikari_panel_video::active_video_panel;
use hikari_shell::WorkspaceHandle;
use hikari_video::sources::{KEYFRAMES_FILE_KEY, TIMECODES_FILE_KEY, is_dummy_video};

use crate::audio_wiring::AppAudioHandle;
use crate::media_commands::{keyframes_file, timecodes_file};
use crate::video_wiring::LiveVideoHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaFile {
    Audio,
    Video,
    Keyframes,
    Timecodes,
}

#[derive(Default)]
struct DroppedMedia(HashMap<DocumentId, Vec<MediaFile>>);

impl Global for DroppedMedia {}

/// Installs the save-time source of qt-final's `[Aegisub Project Garbage]` media rows.
pub fn install_project_garbage(cx: &mut App) {
    cx.set_global(DroppedMedia::default());
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    workspace.update(cx, |workspace, _| {
        workspace.set_project_garbage_source(Rc::new(|document, destination, shown, cx| {
            let mut edits = media_file_garbage(document, destination, shown, cx);
            if let Some(line) = export_filters_to_save(document, cx) {
                edits.push(edit(b"Export Filters", Some(line)));
            }
            edits
        }));
    });
}

/// Records that the user closed the active document's `kind` file, so its row is removed on save.
pub fn media_dropped(kind: MediaFile, cx: &mut App) {
    let Some(document) = active_document(cx) else {
        return;
    };
    if open_media_path(kind, cx).is_none() || !cx.has_global::<DroppedMedia>() {
        return;
    }
    let dropped = cx
        .global_mut::<DroppedMedia>()
        .0
        .entry(document)
        .or_default();
    if !dropped.contains(&kind) {
        dropped.push(kind);
    }
}

fn open_media_path(kind: MediaFile, cx: &App) -> Option<String> {
    let path = match kind {
        MediaFile::Audio => cx.try_global::<AppAudioHandle>()?.path.clone()?,
        MediaFile::Video => cx.try_global::<LiveVideoHandle>()?.0.path()?,
        MediaFile::Keyframes => keyframes_file(cx)?,
        MediaFile::Timecodes => timecodes_file(cx)?,
    };
    let text = path.to_string_lossy().into_owned();
    if is_dummy(&text) {
        return Some(text);
    }
    Some(
        std::path::absolute(&path)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned(),
    )
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
}

fn media_file_garbage(
    document: DocumentId,
    destination: &Path,
    shown: bool,
    cx: &App,
) -> Vec<ProjectGarbageEdit> {
    let dropped = cx
        .try_global::<DroppedMedia>()
        .and_then(|d| d.0.get(&document))
        .map_or(&[][..], Vec::as_slice);
    let folder = destination.parent().unwrap_or(Path::new(""));
    let mut edits = Vec::new();
    for (key, kind) in [
        (&b"Audio File"[..], MediaFile::Audio),
        (b"Video File", MediaFile::Video),
        (TIMECODES_FILE_KEY, MediaFile::Timecodes),
        (KEYFRAMES_FILE_KEY, MediaFile::Keyframes),
    ] {
        match shown.then(|| open_media_path(kind, cx)).flatten() {
            Some(path) => edits.push(edit(key, Some(garbage_path(&path, folder).into_bytes()))),
            None if dropped.contains(&kind) => edits.push(edit(key, None)),
            None => {}
        }
    }
    if let Some(scroll) = grid_scroll_position(document, cx) {
        edits.push(count(b"Scroll Position", i64::from(scroll)));
    }
    if !shown {
        return edits;
    }
    let Some(view) = active_video_panel(cx).and_then(|panel| panel.read(cx).project_view_state(cx))
    else {
        return edits;
    };
    edits.extend(aspect_garbage(view.shown_aspect, view.own_aspect));
    edits.push(edit(
        b"Video Zoom Percent",
        Some(aegisub_decimal(view.display_scale)),
    ));
    edits.push(count(b"Video Position", view.frame));
    edits
}

// MUST KILL: always None until W4's grid exposes its top row; the file's Scroll Position is kept as loaded.
fn grid_scroll_position(_document: DocumentId, _cx: &App) -> Option<i32> {
    None
}

// MUST KILL: always None until W6's Export keeps the chosen filters per document.
fn export_filters_to_save(_document: DocumentId, _cx: &App) -> Option<Vec<u8>> {
    None
}

fn edit(key: &[u8], value: Option<Vec<u8>>) -> ProjectGarbageEdit {
    ProjectGarbageEdit {
        key: key.to_vec(),
        value,
    }
}

fn count(key: &[u8], value: i64) -> ProjectGarbageEdit {
    edit(key, (value > 0).then(|| value.to_string().into_bytes()))
}

fn is_dummy(path: &str) -> bool {
    is_dummy_video(path) || path.starts_with("dummy-audio:")
}

fn garbage_path(path: &str, folder: &Path) -> String {
    if is_dummy(path) {
        return path.to_owned();
    }
    let file = Path::new(path);
    if !folder.as_os_str().is_empty()
        && let Some(relative) = relative_file_path(folder, file)
    {
        return relative;
    }
    with_forward_slashes(file)
}

/// `QDir(folder).relativeFilePath(file)`: `None` when no relative path exists (another drive).
fn relative_file_path(folder: &Path, file: &Path) -> Option<String> {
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

fn with_forward_slashes(path: &Path) -> String {
    PathBuf::from(path).to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_paths_follow_qdir_relative_file_path() {
        let folder = Path::new("/subs/show");
        assert_eq!(garbage_path("/subs/show/ep01.mkv", folder), "ep01.mkv");
        assert_eq!(
            garbage_path("/subs/show/raw/ep01.mkv", folder),
            "raw/ep01.mkv"
        );
        assert_eq!(
            garbage_path("/media/ep01.mkv", folder),
            "../../media/ep01.mkv"
        );
        assert_eq!(
            garbage_path("?dummy:23.976:40000:1920:1080:47:163:254:", folder),
            "?dummy:23.976:40000:1920:1080:47:163:254:"
        );
        assert_eq!(
            garbage_path(
                "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000",
                folder
            ),
            "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000"
        );
        assert_eq!(count(b"Video Position", 0).value, None);
        assert_eq!(count(b"Video Position", 12).value, Some(b"12".to_vec()));
    }
}
