use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::App;
use hikari_document::document_files::{
    ProjectGarbageEdit, aegisub_decimal, aspect_garbage, relative_file_path,
};
use hikari_document::{DocumentId, SavePlan, SubtitleDocument};
use hikari_hss_session::HssBinding;
use hikari_panel_grid::grid_scroll_position;
use hikari_panel_video::video_panel_in;
use hikari_settings::WindowId;
use hikari_shell::WorkspaceHandle;
use hikari_tools_ui::export_filters_to_save;
use hikari_video::sources::{KEYFRAMES_FILE_KEY, TIMECODES_FILE_KEY};
use hikari_workspace::{AUDIO_TRACK_KEY, nearest_project_root};

use crate::media_tabs::is_dummy_media;
use crate::tab_media::{MediaFile, tab_media};

/// Installs the save-time source of qt-final's `[Aegisub Project Garbage]` media rows.
pub fn install_project_garbage(cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    workspace.update(cx, |workspace, _| {
        workspace.set_project_garbage_source(Rc::new(|document, destination, shown_in, cx| {
            let mut edits = media_file_garbage(document, destination, shown_in, cx);
            if let Some(line) = export_filters_to_save(document, cx) {
                edits.push(edit(b"Export Filters", Some(line)));
            }
            edits
        }));
    });
}

fn media_file_garbage(
    document: DocumentId,
    destination: &Path,
    shown_in: Option<WindowId>,
    cx: &App,
) -> Vec<ProjectGarbageEdit> {
    let Some(media) = tab_media(document, cx) else {
        return Vec::new();
    };
    let folder = destination.parent().unwrap_or(Path::new(""));
    let mut edits = Vec::new();
    for (key, kind, file) in [
        (&b"Audio File"[..], MediaFile::Audio, &media.opened_audio),
        (b"Video File", MediaFile::Video, &media.video),
        (TIMECODES_FILE_KEY, MediaFile::Timecodes, &media.timecodes),
        (KEYFRAMES_FILE_KEY, MediaFile::Keyframes, &media.keyframes),
    ] {
        if !file.is_empty() {
            edits.push(edit(key, Some(garbage_path(file, folder).into_bytes())));
        } else if media.dropped.contains(&kind) {
            edits.push(edit(key, None));
        }
    }
    if !media.opened_audio.is_empty() {
        let track = (!is_dummy_media(&media.opened_audio))
            .then_some(media.audio_track)
            .flatten()
            .filter(|&track| track >= 0);
        edits.push(edit(
            AUDIO_TRACK_KEY,
            track.map(|track| track.to_string().into_bytes()),
        ));
    } else if media.dropped.contains(&MediaFile::Audio) {
        edits.push(edit(AUDIO_TRACK_KEY, None));
    }
    if let Some(scroll) = grid_scroll_position(document, cx) {
        edits.push(count(
            b"Scroll Position",
            i64::try_from(scroll).unwrap_or(i64::MAX),
        ));
    }
    let Some(view) = shown_in
        .and_then(|window| video_panel_in(window, cx))
        .and_then(|panel| panel.read(cx).project_view_state(cx))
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

/// Names the media files outside the Project of a `.hss` by their full paths, which a save leaves out. Those that the file
/// names already stay as they are.
pub(crate) fn keep_to_project(plan: &mut SavePlan, cx: &App) {
    if plan.snapshot.parts.native.is_none() {
        return;
    }
    let named = SubtitleDocument::new(plan.snapshot.parts.clone());
    if HssBinding::of(&named).is_none() {
        return;
    }
    let Some(media) = tab_media(plan.document, cx) else {
        return;
    };
    let Some(project) = nearest_project_root(&plan.destination) else {
        return;
    };
    let files = [
        (&b"Audio File"[..], &media.opened_audio),
        (b"Video File", &media.video),
        (TIMECODES_FILE_KEY, &media.timecodes),
        (KEYFRAMES_FILE_KEY, &media.keyframes),
    ];
    for (key, file) in files {
        let is_inside = relative_file_path(&project, Path::new(file))
            .is_some_and(|path| !path.starts_with("../"));
        let edits = plan.project_garbage.iter_mut();
        for edit in edits.filter(|edit| edit.key == key && edit.value.is_some()) {
            let is_named = !plan.save_as && edit.value == named.project_garbage(key);
            if !is_dummy_media(file) && !is_inside && !is_named {
                edit.value = Some(with_forward_slashes(Path::new(file)).into_bytes());
            }
        }
    }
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

fn garbage_path(path: &str, folder: &Path) -> String {
    if is_dummy_media(path) {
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

fn with_forward_slashes(path: &Path) -> String {
    PathBuf::from(path).to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_panel_video::VideoPanelView;
    use hikari_shell::{
        I18nEntity, WorkspaceEntity, install_shell_globals, note_window_panel,
        register_shell_window,
    };

    use super::*;
    use crate::tab_media::update_tab_media;

    #[gpui::test]
    fn a_save_writes_the_frame_shown_in_the_documents_window(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install_project_garbage(cx);
            workspace
        });
        cx.add_window(|window, cx| {
            let shell = register_shell_window(window, cx);
            note_window_panel(&cx.entity(), window, cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            let mut panel = VideoPanelView::new(shell, i18n, cx);
            panel.set_dummy_video(1280, 720, cx);
            panel.seek_to_frame(7, cx);
            panel
        });
        let id = cx.update(|cx| {
            let document = SubtitleDocument::new(load_ass(b"[Events]\n").document);
            let id = workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx));
            update_tab_media(id, cx, |media| media.set_video("/v/ep01.mkv".to_owned()));
            id
        });
        let writes_the_frame = |cx: &mut TestAppContext| {
            let plan = workspace.update(cx, |workspace, cx| {
                workspace.prepare_save(id, Some(PathBuf::from("/v/ep01.ass")), None, cx)
            });
            let edits = plan.expect("save plan").project_garbage;
            edits.contains(&count(b"Video Position", 7))
        };
        assert!(writes_the_frame(cx));

        let other = cx
            .add_window(|_, _| gpui::Empty)
            .update(cx, |_, window, cx| register_shell_window(window, cx));
        workspace.update(cx, |workspace, cx| {
            assert!(workspace.activate_window(other.expect("open"), cx));
        });
        assert!(writes_the_frame(cx));
    }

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

    #[gpui::test]
    fn media_file_garbage_writes_and_clears_audio_track(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install_project_garbage(cx);
            workspace
        });
        let id = workspace.update(cx, |workspace, cx| {
            let document = SubtitleDocument::new(load_ass(b"[Events]\n").document);
            workspace.create_unsaved(document, cx)
        });
        let edits = |cx: &mut TestAppContext| {
            workspace
                .update(cx, |workspace, cx| {
                    workspace.prepare_save(id, Some(PathBuf::from("/v/ep01.ass")), None, cx)
                })
                .expect("save plan")
                .project_garbage
        };

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.set_video("/v/ep01.mkv".into());
                media.audio_track = Some(2);
                media.set_audio("/v/ep01.mkv".into());
            });
        });
        assert!(edits(cx).contains(&edit(AUDIO_TRACK_KEY, Some(b"2".to_vec()))));

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.audio_track = Some(0);
            });
        });
        assert!(edits(cx).contains(&edit(AUDIO_TRACK_KEY, Some(b"0".to_vec()))));

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.set_audio("dummy-audio:silence?sr=44100&bd=16&ch=1&ln=44100".into());
                media.audio_track = Some(2);
            });
        });
        assert!(edits(cx).contains(&edit(AUDIO_TRACK_KEY, None)));

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.set_audio("/v/other.mka".into());
                media.audio_track = None;
            });
        });
        assert!(edits(cx).contains(&edit(AUDIO_TRACK_KEY, None)));

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.set_audio(String::new());
                media.mark_dropped(MediaFile::Audio, true);
            });
        });
        assert!(edits(cx).contains(&edit(AUDIO_TRACK_KEY, None)));

        cx.update(|cx| {
            update_tab_media(id, cx, |media| {
                media.mark_dropped(MediaFile::Audio, false);
            });
        });
        assert!(!edits(cx).iter().any(|entry| entry.key == AUDIO_TRACK_KEY));
    }
}
