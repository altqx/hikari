use std::path::{Path, PathBuf};

use gpui::{App, SharedString};
use hikari_ass::{ConversionReport, ConversionResult};
use hikari_document::{Command, DocumentId, Selection, SubtitleDocument};
use hikari_seams::Timecodes;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, DocumentSessionEntity, LogNoticeRequest, LogSeverity, SettingsHandle,
    WorkspaceHandle, document_settings_window, media_session_in, post_notice,
};
use hikari_subtitle::{LineId, SubtitleFormat};
use hikari_tools::conversion::convert_document_with_collate_from_hub;
use hikari_tools::style_manager::StyleCatalogs;

use super::dialog_window::{tr, tr_args, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::saving::{Then, tab_title};
use crate::document_commands::{SaveFailure, window_of};

/// qt-final's `extensionFor`: the extension a document's own format is saved with.
pub(super) fn own_extension(format: SubtitleFormat) -> &'static str {
    match format {
        SubtitleFormat::Ass | SubtitleFormat::PlainText => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::TmPlayer | SubtitleFormat::MicroDvd | SubtitleFormat::Mpl2 => "txt",
    }
}

pub(super) fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case(extension))
}

fn becomes_ass(format: SubtitleFormat, path: &Path) -> bool {
    own_extension(format) != "ass" && has_extension(path, "ass")
}

/// The extension of a document whose format holds more than a Document shows, such as `.hss`.
pub(super) fn native_extension(id: DocumentId, cx: &App) -> Option<&'static str> {
    let entity = session(id, cx)?;
    let native = entity.read(cx).parts().native.as_ref()?;
    Some(native.format().extension())
}

pub(super) fn ending_in(path: PathBuf, extension: &str) -> PathBuf {
    if has_extension(&path, extension) {
        return path;
    }
    with_extension_added(path, extension)
}

pub(super) fn with_extension_added(path: PathBuf, extension: &str) -> PathBuf {
    let mut name = path.into_os_string();
    name.push(".");
    name.push(extension);
    name.into()
}

/// qt-final's `saveTargetFor`: `path`, ending in `.ass` or in the format's own extension.
pub(super) fn save_target(format: SubtitleFormat, path: PathBuf) -> PathBuf {
    if becomes_ass(format, &path) {
        return path;
    }
    ending_in(path, own_extension(format))
}

fn session(id: DocumentId, cx: &App) -> Option<gpui::Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .session_entity(id)
}

pub(super) fn format_of(id: DocumentId, cx: &App) -> Option<SubtitleFormat> {
    Some(session(id, cx)?.read(cx).parts().format)
}

pub(crate) fn video_frame_ms(window: WindowId, cx: &App) -> Option<f64> {
    let media = media_session_in(window, cx)?;
    let media = media.read(cx);
    media.timeline().video_path()?;
    match media.timeline().timecodes() {
        Timecodes::Cfr {
            fps_num, fps_den, ..
        } => Some(1000.0 * *fps_den as f64 / *fps_num as f64),
        Timecodes::Vfr {
            default_frame_ms, ..
        } => Some(*default_frame_ms),
        Timecodes::None => None,
    }
}

/// `None` when Settings › Conversion has no valid frame rate.
fn converted(id: DocumentId, source: &SubtitleDocument, cx: &App) -> Option<ConversionResult> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let window = document_settings_window(id, cx);
    convert_document_with_collate_from_hub(
        source,
        SubtitleFormat::Ass,
        settings.hub(),
        window,
        &StyleCatalogs::new(super::style_catalog_folder(cx)),
        video_frame_ms(window, cx),
        |a, b| {
            let lower = |text: &[u8]| String::from_utf8_lossy(text).to_lowercase();
            lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
        },
    )
    .ok()
    .flatten()
}

fn changes(id: DocumentId, r: &ConversionReport, cx: &App) -> Vec<SharedString> {
    let style = cx.try_global::<SettingsHandle>().map(|h| {
        h.0.read(cx)
            .text(ids::CONVERT_STYLE, document_settings_window(id, cx))
    });
    let style = [("arg1", style.unwrap_or_default())];
    [
        ("conversion-comment-line-s-removed", r.comments_removed),
        ("conversion-drawing-s-removed", r.drawings_cleared),
        ("conversion-line-s-left-without-text", r.empty_removed),
        ("conversion-duplicate-line-s-removed", r.duplicates_removed),
        (
            "conversion-lines-are-sorted-by-time",
            i32::from(r.reordered),
        ),
        (
            "conversion-formatting-tags-converted-or-removed",
            r.text_changed,
        ),
        ("conversion-line-s-get-the-conversion", r.fields_dropped),
        (
            "conversion-bookmarks-hidden-lines-and-groups",
            r.markers_dropped,
        ),
        (
            "conversion-times-changed-rounding-frames-or",
            r.times_changed,
        ),
    ]
    .into_iter()
    .filter(|&(_, count)| count > 0)
    .map(|(key, count)| tr_count(cx, key, i64::from(count), &style))
    .collect()
}

/// Asks before a save that turns `id` into ASS, listing what changes; runs `then` when none is needed.
pub(super) fn confirm(id: DocumentId, path: &Path, then: Then, cancelled: Then, cx: &mut App) {
    let Some(entity) = session(id, cx) else {
        cancelled(cx);
        return;
    };
    if !becomes_ass(entity.read(cx).parts().format, path) {
        then(cx);
        return;
    }
    let title = tr(cx, "documents-save-as-ass");
    let result = converted(id, entity.read(cx).document(), cx);
    let message = match result {
        Some(result) => Message {
            id: "convertToAssQuestion",
            severity: Severity::Info,
            title,
            text: tr_args(
                cx,
                "documents-convert-to-ass-before-saving",
                &[("arg1", tab_title(id, cx))],
            ),
            detail: changes(id, &result.report, cx),
            accept: tr(cx, "documents-convert-to-ass"),
            reject: Some(tr(cx, "documents-cancel")),
            default: DefaultButton::Accept,
            destructive: false,
        },
        None => {
            let message = Message {
                id: "convertToAssProblem",
                severity: Severity::Error,
                title,
                text: tr(cx, "documents-the-frame-rate-in-settings"),
                detail: Vec::new(),
                accept: tr(cx, "documents-ok"),
                reject: None,
                default: DefaultButton::Accept,
                destructive: false,
            };
            ask(message, Box::new(move |_, cx| cancelled(cx)), cx);
            return;
        }
    };
    ask(
        message,
        Box::new(move |convert, cx| if convert { then(cx) } else { cancelled(cx) }),
        cx,
    );
}

fn refused(why: String) -> SaveFailure {
    SaveFailure::Refused(CommandError::Execution(why))
}

/// Converts `id` in one undo step when it is about to be written to an `.ass` file in another format.
pub(crate) fn convert_for_save(
    id: DocumentId,
    destination: &Path,
    cx: &mut App,
) -> Result<(), SaveFailure> {
    let Some(entity) = session(id, cx) else {
        return Ok(());
    };
    if !becomes_ass(entity.read(cx).parts().format, destination) {
        return Ok(());
    }
    entity
        .update(cx, |doc, cx| doc.prepare_save_with_flush(cx).map(drop))
        .map_err(|err| refused(format!("cannot save document: {err:?}")))?;
    let title = tr(cx, "documents-save-as-ass");
    let Some(result) = converted(id, entity.read(cx).document(), cx) else {
        let text = tr(cx, "documents-the-frame-rate-in-settings");
        let mut notice = LogNoticeRequest::new(LogSeverity::Error, title, text.clone());
        notice.window = window_of(id, cx);
        post_notice(cx, notice);
        return Err(SaveFailure::NotConverted(CommandError::Execution(
            text.to_string(),
        )));
    };
    let ConversionResult { document, report } = result;
    let ran = entity.update(cx, |doc, cx| {
        let touches = doc.document().lines().map(|line| line.id).collect();
        let revision = doc.session().revision();
        let command = Command::new(
            "Subtitles conversion",
            revision,
            touches,
            false,
            |d: &mut SubtitleDocument| {
                *d = document;
                true
            },
        );
        let ran = doc.run(command, cx);
        if ran.is_ok() {
            let kept = |line: &LineId| doc.document().row(*line).is_some();
            let mut selection: Selection = doc.selection().clone();
            selection.selected.retain(kept);
            selection.active = selection
                .active
                .filter(kept)
                .or_else(|| doc.document().lines().next().map(|line| line.id));
            selection.anchor = selection.active;
            selection.extent = None;
            doc.set_selection(selection, cx);
        }
        ran
    });
    ran.map_err(|err| refused(format!("cannot convert to ASS: {err:?}")))?;
    let changes = changes(id, &report, cx);
    if !changes.is_empty() {
        let mut notice = LogNoticeRequest::new(LogSeverity::Info, title, changes.join(" "));
        notice.window = window_of(id, cx);
        post_notice(cx, notice);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{DraftChange, LoadCompletion, start_background_load};
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, WorkspaceEntity, install_shell_globals, set_app_log_sink};
    use hikari_subtitle::DocumentTime;
    use hikari_task_pool::TaskPool;

    use super::*;
    use crate::document_commands::save_document;

    fn open(path: &Path, workspace: &gpui::Entity<WorkspaceEntity>, cx: &mut App) -> DocumentId {
        let pool = TaskPool::new(1);
        let (_, loaded) = start_background_load(&pool, path.to_path_buf(), None, None);
        let Ok(LoadCompletion::Loaded(staged)) = loaded.recv() else {
            panic!("{} loads", path.display());
        };
        workspace
            .update(cx, |w, cx| w.activate_staged(staged, cx))
            .expect("opens")
    }

    #[gpui::test]
    fn files_in_other_formats_are_never_mixed_with_ass_on_disk(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("hikari-formats-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));

            let sources = [
                (
                    "a.srt",
                    "1\r\n00:00:01,000 --> 00:00:02,000\r\nHello\r\n\r\n",
                ),
                ("dvd.sub", "{24}{48}Hello\r\n"),
                ("mpl.txt", "[10][20]Hello\r\n"),
                ("tm.txt", "00:00:01:Hello\r\n"),
            ];
            for (name, source) in sources {
                let own = dir.join(name);
                fs::write(&own, source).expect("source");
                let id = open(&own, &workspace, cx);
                assert_ne!(format_of(id, cx), Some(SubtitleFormat::Ass), "{name}");

                let ass = dir.join(format!("{name}.ASS"));
                save_document(id, Some(ass.clone()), cx).expect("saves");
                let undone = session(id, cx)
                    .expect("open")
                    .update(cx, |s, cx| s.undo(cx));
                assert!(undone, "{name}");
                save_document(id, None, cx).expect("saves again");
                let written = fs::read_to_string(&ass).expect("written");
                assert!(written.contains("[Script Info]"), "{name}: {written}");
                assert!(written.contains("Dialogue: "), "{name}: {written}");
                assert_eq!(fs::read_to_string(&own).expect("source"), source);
            }

            let lyrics = dir.join("song.lrc");
            let source = "[00:01.00]Hello\n[00:02.00]World\n";
            fs::write(&lyrics, source).expect("lyrics");
            let id = open(&lyrics, &workspace, cx);
            assert_eq!(workspace.read(cx).destination(id), None);
            assert_eq!(tab_title(id, cx), "song.ass");
            assert!(save_document(id, None, cx).is_err(), "Save asks for a name");
            save_document(id, Some(dir.join("song.ass")), cx).expect("saves");
            let written = fs::read_to_string(dir.join("song.ass")).expect("written");
            assert!(written.contains("Hello"), "{written}");
            assert_eq!(fs::read_to_string(&lyrics).expect("lyrics"), source);

            let id = open(&dir.join("a.srt"), &workspace, cx);
            settings.update(cx, |s, cx| {
                for (setting, value) in [
                    (ids::CONVERT_STYLE, "Sign"),
                    (ids::CONVERT_RESOLUTION_WIDTH, "1920"),
                    (ids::CONVERT_RESOLUTION_HEIGHT, "1080"),
                    (ids::CONVERT_ASS_TAGS_TO_INSERT_IN_LINE, r"{\be1}"),
                ] {
                    s.set(setting, value, cx).expect("setting");
                }
                s.set(ids::CONVERT_NEW_END_TIMES, true, cx)
                    .expect("setting");
                s.set(ids::CONVERT_TIME_PER_CHARACTER, 250_i64, cx)
                    .expect("setting");
            });
            let set = dir.join("settings.ass");
            save_document(id, Some(set.clone()), cx).expect("saves");
            let written = fs::read_to_string(&set).expect("written");
            for expected in [
                "PlayResX: 1920",
                "PlayResY: 1080",
                "Style: Sign,",
                r"{\be1}Hello",
                "0:00:01.00,0:00:03.75,Sign",
            ] {
                assert!(written.contains(expected), "{expected}: {written}");
            }

            let id = open(&dir.join("a.srt"), &workspace, cx);
            settings
                .update(cx, |s, cx| s.set(ids::CONVERT_FPS, "0".to_owned(), cx))
                .expect("setting");
            let refused = dir.join("refused.ass");
            let notices = Rc::new(Cell::new(0));
            let posted = Rc::clone(&notices);
            set_app_log_sink(cx, move |_, _| posted.set(posted.get() + 1));
            notices.take();
            assert!(save_document(id, Some(refused.clone()), cx).is_err());
            assert!(!refused.exists());
            assert_eq!(notices.take(), 1, "refused conversion");

            let folder = dir.join("folder.srt");
            fs::create_dir(&folder).expect("folder");
            assert!(save_document(id, Some(folder), cx).is_err());
            assert_eq!(notices.take(), 1, "a folder has that name");

            let session = workspace.read(cx).session_entity(id).expect("open");
            session.update(cx, |doc, cx| {
                let line = doc.document().lines().next().expect("a line").id;
                let change = DraftChange {
                    end: Some(DocumentTime::from_microseconds(0)),
                    ..DraftChange::default()
                };
                doc.edit_draft(line, &change, cx);
            });
            assert!(save_document(id, None, cx).is_err());
            assert_eq!(notices.take(), 1, "invalid line");
        });

        let target = |format, path: &str| save_target(format, path.into());
        assert_eq!(target(SubtitleFormat::Srt, "/s/a"), Path::new("/s/a.srt"));
        assert_eq!(
            target(SubtitleFormat::Srt, "/s/a.ass"),
            Path::new("/s/a.ass")
        );
        assert_eq!(
            target(SubtitleFormat::Ass, "/s/a.srt"),
            Path::new("/s/a.srt.ass")
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
