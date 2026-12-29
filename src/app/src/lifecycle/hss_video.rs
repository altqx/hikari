//! The bars over a `.hss` about its video: another one than it was timed to, or one outside the Project.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Global};
use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_hss::{VideoCheck, format_hss_number, format_hss_time};
use hikari_hss_session::{
    HssBinding, LocalPath, VideoDifference, note_first_video, set_video_check, video_difference,
};
use hikari_seams::Timecodes;
use hikari_settings::{UserFolder, write_file_atomically};
use hikari_shell::{
    BarCommand, CommandRegistry, InlineBarAction, InlineBarSeverity, InlineBarSpec, PushButtonKind,
    WorkspaceHandle, media_session_in,
};
use hikari_subtitle::DocumentTime;
use serde_json::{Value, json};

use super::dialog_window::{tr, tr_args};
use crate::document_commands::document_to_save;
use crate::media_tabs::{is_dummy_media, media_document, window_showing};
use crate::tab_media::{MediaFile, tab_media};

const USE_THIS_VIDEO: &str = "app.hss.use_this_video";
const CLOSE_OTHER_VIDEO: &str = "app.hss.close_other_video";
const CLOSE_LOCAL_VIDEO: &str = "app.hss.close_local_video";
const OPEN_VIDEO: &str = "GLOBAL_OPEN_VIDEO";
const VIDEO_KEY: &str = "Video File";
const AUDIO_TRACK_KEY: &str = "Audio Track";
const FILE_KEYS: [&str; 4] = [VIDEO_KEY, "Audio File", "Keyframes File", "Timecodes File"];

/// The files of each `.hss` that it can't name, by the `.hss` and then by the key they'd have in it.
type FilesOnThisComputer = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Default)]
struct VideoBars {
    /// The videos whose difference the user closed.
    accepted: HashSet<(DocumentId, String)>,
    /// The videos that the last save couldn't name.
    left_out: HashMap<DocumentId, String>,
    store: Option<PathBuf>,
}

impl Global for VideoBars {}

/// The open video of `id`, with what a `video-check` says about it.
fn open_video(id: DocumentId, cx: &App) -> Option<(String, VideoCheck)> {
    let media = tab_media(id, cx)?;
    if media.video.is_empty() || is_dummy_media(&media.video) {
        return None;
    }
    let session = media_session_in(window_showing(id, cx)?, cx)?;
    let timeline = session.read(cx).timeline();
    if timeline.video_path() != Some(Path::new(&media.video)) {
        return None;
    }
    let video = timeline.video()?;
    let frames = u64::try_from(video.frame_count).ok().filter(|n| *n > 0)?;
    let own_rate = match timeline.timecodes() {
        Timecodes::Cfr {
            fps_num, fps_den, ..
        } if media.timecodes.is_empty() => Some((*fps_num, *fps_den)),
        _ => None,
    };
    let fps = match own_rate {
        Some((rate, 1)) => rate.to_string(),
        Some((frames, seconds)) => format!("{frames}/{seconds}"),
        None if video.duration_ms > 0 => {
            format_hss_number(frames as f64 * 1000.0 / video.duration_ms as f64)
        }
        None => return None,
    };
    let check = VideoCheck {
        frames,
        fps,
        duration: DocumentTime::from_microseconds(video.duration_ms * 1000),
    };
    Some((media.video.clone(), check))
}

/// Notes the first video that is opened with the shown `.hss`, for its next save.
pub(crate) fn note_opened_video(cx: &mut App) {
    let Some(id) = media_document(cx) else {
        return;
    };
    let Some((_, check)) = open_video(id, cx) else {
        return;
    };
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let Some(session) = workspace.session_entity(id) else {
        return;
    };
    let has_place = HssBinding::of(session.read(cx).session().document())
        .is_some_and(|hss| hss.video_check().is_none());
    if has_place {
        session.update(cx, |session, cx| {
            session.update_session(cx, |session| note_first_video(session, &check))
        });
    }
    crate::banners::changed(cx);
}

fn button(label: &str, command: &str, cx: &App) -> InlineBarAction {
    InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: true,
        command: BarCommand::new(command),
    }
}

fn rounded_rate(rate: f64) -> String {
    format_hss_number((rate * 1000.0).round() / 1000.0)
}

fn difference_text(difference: VideoDifference, cx: &App) -> String {
    let (id, now, was) = match difference {
        VideoDifference::Frames { now, was } => {
            ("hss-bar-other-frames", now.to_string(), was.to_string())
        }
        VideoDifference::Rate { now, was } => {
            ("hss-bar-other-rate", rounded_rate(now), rounded_rate(was))
        }
        VideoDifference::Length { now, was } => (
            "hss-bar-other-length",
            format_hss_time(now),
            format_hss_time(was),
        ),
    };
    tr_args(cx, id, &[("now", now), ("was", was)]).to_string()
}

fn other_video_bar(id: DocumentId, hss: &HssBinding, cx: &App) -> Option<InlineBarSpec> {
    let was = hss.video_check()?;
    let (video, now) = open_video(id, cx)?;
    let difference = video_difference(was, &now)?;
    let bars = cx.try_global::<VideoBars>()?;
    if bars.accepted.contains(&(id, video)) {
        return None;
    }
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity: InlineBarSeverity::Warning,
        icon_role: None,
        text: difference_text(difference, cx),
        progress: None,
        actions: vec![
            button("hss-bar-use-this-video", USE_THIS_VIDEO, cx),
            button("hss-bar-open-another-video", OPEN_VIDEO, cx),
        ],
        close: Some(BarCommand::new(CLOSE_OTHER_VIDEO)),
    })
}

fn local_video_bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let video = cx.try_global::<VideoBars>()?.left_out.get(&id)?;
    let shown = &tab_media(id, cx)?.video;
    if with_slashes(shown) != *video {
        return None;
    }
    let name = video.rsplit('/').next().unwrap_or(video).to_owned();
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity: InlineBarSeverity::Info,
        icon_role: None,
        text: tr_args(cx, "hss-bar-local-video", &[("file", name)]).to_string(),
        progress: None,
        actions: vec![button("hss-bar-choose-another-video", OPEN_VIDEO, cx)],
        close: Some(BarCommand::new(CLOSE_LOCAL_VIDEO)),
    })
}

/// The first bar about the video of `id` that applies.
pub(super) fn bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let hss = HssBinding::of(workspace.session(id, cx)?.document())?;
    other_video_bar(id, hss, cx).or_else(|| local_video_bar(id, cx))
}

fn use_this_video(id: DocumentId, cx: &mut App) -> bool {
    let Some((_, check)) = open_video(id, cx) else {
        return false;
    };
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let Some(session) = workspace.session_entity(id) else {
        return false;
    };
    session.update(cx, |session, cx| {
        let revision = session.session().revision();
        let edit = |document: &mut SubtitleDocument| set_video_check(document, &check);
        let command = Command::new("Use this video", revision, BTreeSet::new(), false, edit);
        session.run(command, cx).is_ok()
    })
}

fn with_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// `None` when the store is there but can't be read, so that nothing is written over it.
fn read_files(store: &Path) -> Option<FilesOnThisComputer> {
    match fs::read(store) {
        Ok(json) => serde_json::from_slice(&json).ok(),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(BTreeMap::new()),
        Err(_) => None,
    }
}

fn name_in_store(hss: &Path) -> String {
    with_slashes(&hss.to_string_lossy())
}

fn write_files(store: &Path, files: &FilesOnThisComputer) -> io::Result<()> {
    write_file_atomically(store, &serde_json::to_vec_pretty(files)?, None)
}

/// Keeps the media files a save of `id` to `hss` had to leave out, and gives those the user should still hear of.
pub(super) fn keep_on_this_computer(
    id: DocumentId,
    hss: &Path,
    left_out: Vec<LocalPath>,
    cx: &mut App,
) -> Vec<LocalPath> {
    let Some(store) = cx.default_global::<VideoBars>().store.clone() else {
        return left_out;
    };
    let media = tab_media(id, cx).cloned();
    let named: Vec<&str> = media.as_ref().map_or_else(Vec::new, |media| {
        let held = [
            &media.video,
            &media.opened_audio,
            &media.keyframes,
            &media.timecodes,
        ];
        let keys = FILE_KEYS.into_iter().zip(held);
        keys.filter(|(_, file)| !file.is_empty())
            .map(|(key, _)| key)
            .collect()
    });
    let Some(mut files) = read_files(&store) else {
        return left_out;
    };
    let before = files.clone();
    let mut kept = files.remove(&name_in_store(hss)).unwrap_or_default();
    let known_video = kept.get(VIDEO_KEY).cloned();
    kept.retain(|key, _| !named.contains(&key.as_str()));
    for local in &left_out {
        if FILE_KEYS.contains(&local.key.as_str()) {
            kept.insert(local.key.clone(), local.path.clone());
        }
    }
    if let Some(media) = media.as_ref() {
        if !media.opened_audio.is_empty() {
            let track = (!is_dummy_media(&media.opened_audio))
                .then_some(media.audio_track)
                .flatten()
                .filter(|&track| track >= 0);
            match track {
                Some(track) => {
                    kept.insert(AUDIO_TRACK_KEY.to_owned(), track.to_string());
                }
                None => {
                    kept.remove(AUDIO_TRACK_KEY);
                }
            }
        } else if media.dropped.contains(&MediaFile::Audio) {
            kept.remove(AUDIO_TRACK_KEY);
        }
    }
    let new_video = kept
        .get(VIDEO_KEY)
        .filter(|video| known_video.as_ref() != Some(*video))
        .cloned();
    if !kept.is_empty() {
        files.insert(name_in_store(hss), kept);
    }
    if files != before
        && let Err(error) = write_files(&store, &files)
    {
        eprintln!("{}: {error}", store.display());
        return left_out;
    }
    if let Some(video) = new_video {
        let bars = cx.default_global::<VideoBars>();
        bars.left_out.insert(id, video);
        crate::banners::changed(cx);
    }
    let video = left_out.iter().find(|local| local.key == VIDEO_KEY);
    let video = video.map(|local| local.path.clone());
    let others = left_out.into_iter();
    others
        .filter(|local| Some(&local.path) != video.as_ref())
        .collect()
}

/// A copy of `document`, read from `hss`, with the media files this computer keeps for it.
pub(crate) fn with_files_on_this_computer(
    document: &SubtitleDocument,
    hss: &Path,
    cx: &App,
) -> Option<SubtitleDocument> {
    HssBinding::of(document)?;
    let store = cx.try_global::<VideoBars>()?.store.as_deref()?;
    let kept = read_files(store)?.remove(&name_in_store(hss))?;
    let mut named = document.clone();
    for (key, file) in kept {
        if named.project_garbage(key.as_bytes()).is_none() {
            named.set_project_garbage(key.as_bytes(), file.into_bytes());
        }
    }
    Some(named)
}

pub(crate) fn install_store(cx: &mut App) {
    let file = UserFolder::current().root().join("hss-local-files.json");
    cx.default_global::<VideoBars>().store = Some(file);
}

pub(super) fn register(cx: &mut App) {
    cx.default_global::<VideoBars>();
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(USE_THIS_VIDEO, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            Ok(json!({ "used": use_this_video(id, cx) }))
        });
        reg.register_handler(CLOSE_OTHER_VIDEO, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            if let Some((video, _)) = open_video(id, cx) {
                let bars = cx.default_global::<VideoBars>();
                bars.accepted.insert((id, video));
            }
            crate::banners::changed(cx);
            Ok(Value::Null)
        });
        reg.register_handler(CLOSE_LOCAL_VIDEO, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            cx.default_global::<VideoBars>().left_out.remove(&id);
            crate::banners::changed(cx);
            Ok(Value::Null)
        });
    });
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::background_save::drain;
    use crate::background_save::tests::Desk;
    use crate::project_garbage::install_project_garbage;
    use crate::tab_media::update_tab_media;

    const EPISODE: &str =
        "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> Mine\n";

    #[gpui::test]
    fn a_video_outside_the_project_stays_out_of_the_file_and_is_found_again(
        cx: &mut TestAppContext,
    ) {
        let (desk, id, file) = cx.update(|cx| {
            let desk = Desk::new("hss-local-video", cx);
            install_project_garbage(cx);
            cx.default_global::<VideoBars>().store = Some(desk.folder.join("user/local.json"));
            let project = desk.folder.join("show");
            fs::create_dir_all(project.join(".hikari")).unwrap();
            let file = project.join("ep04.hss");
            fs::write(&file, EPISODE).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let video = desk.folder.join("raws/ep04.mkv");
            update_tab_media(id, cx, |media| {
                media.set_video(video.to_string_lossy().into_owned());
            });
            desk.save(id, "outside", None, cx);
            desk.start.send(()).unwrap();
            assert!(drain(cx).is_empty());
            (desk, id, file)
        });
        cx.update(|cx| {
            let video = with_slashes(&desk.folder.join("raws/ep04.mkv").to_string_lossy());
            assert_eq!(fs::read_to_string(&file).unwrap(), EPISODE);
            let shown = local_video_bar(id, cx).expect("a bar");
            assert!(
                shown.text.starts_with("ep04.mkv is outside"),
                "{}",
                shown.text
            );

            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            let named = with_files_on_this_computer(session.document(), &file, cx).unwrap();
            assert_eq!(
                named.project_garbage(VIDEO_KEY.as_bytes()),
                Some(video.into_bytes())
            );

            cx.default_global::<VideoBars>().left_out.clear();
            desk.save(id, "again", None, cx);
            assert!(drain(cx).is_empty());
            assert!(local_video_bar(id, cx).is_none(), "said once for a path");
        });
    }

    #[gpui::test]
    fn hss_save_persists_and_clears_audio_track_in_local_store(cx: &mut TestAppContext) {
        let (desk, id, file) = cx.update(|cx| {
            let desk = Desk::new("hss-audio-track", cx);
            install_project_garbage(cx);
            cx.default_global::<VideoBars>().store = Some(desk.folder.join("user/local.json"));
            let project = desk.folder.join("show");
            fs::create_dir_all(project.join(".hikari")).unwrap();
            let file = project.join("ep04.hss");
            fs::write(&file, EPISODE).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let video = project.join("ep04.mkv");
            update_tab_media(id, cx, |media| {
                let video = video.to_string_lossy().into_owned();
                media.set_video(video.clone());
                media.audio_track = Some(2);
                media.set_audio(video);
            });
            desk.save(id, "save-track-2", None, cx);
            desk.start.send(()).unwrap();
            assert!(drain(cx).is_empty());
            (desk, id, file)
        });
        cx.update(|cx| {
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            let named = with_files_on_this_computer(session.document(), &file, cx).unwrap();
            assert_eq!(hikari_workspace::saved_view(&named).audio_track, Some(2));
            assert!(local_video_bar(id, cx).is_none());

            update_tab_media(id, cx, |media| media.audio_track = Some(0));
            desk.save(id, "save-track-0", None, cx);
            assert!(drain(cx).is_empty());
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            let named = with_files_on_this_computer(session.document(), &file, cx).unwrap();
            assert_eq!(hikari_workspace::saved_view(&named).audio_track, Some(0));

            update_tab_media(id, cx, |media| {
                media.set_audio("dummy-audio:silence?sr=44100&bd=16&ch=1&ln=44100".into());
                media.audio_track = Some(2);
            });
            desk.save(id, "dummy-audio", None, cx);
            assert!(drain(cx).is_empty());
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            assert!(with_files_on_this_computer(session.document(), &file, cx).is_none());

            let replacement = desk.folder.join("show/ep04.mkv");
            update_tab_media(id, cx, |media| {
                let replacement = replacement.to_string_lossy().into_owned();
                media.set_audio(replacement);
                media.audio_track = Some(1);
            });
            desk.save(id, "save-track-1", None, cx);
            assert!(drain(cx).is_empty());
            update_tab_media(id, cx, |media| {
                media.set_audio(
                    desk.folder
                        .join("show/alt.mka")
                        .to_string_lossy()
                        .into_owned(),
                );
                media.audio_track = None;
            });
            desk.save(id, "replaced-audio-no-track", None, cx);
            assert!(drain(cx).is_empty());
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            assert!(with_files_on_this_computer(session.document(), &file, cx).is_none());

            update_tab_media(id, cx, |media| {
                media.set_audio(String::new());
                media.mark_dropped(MediaFile::Audio, true);
            });
            desk.save(id, "drop-audio", None, cx);
            assert!(drain(cx).is_empty());
            let session = desk.workspace.read(cx).session(id, cx).unwrap();
            assert!(with_files_on_this_computer(session.document(), &file, cx).is_none());
        });
    }
}
