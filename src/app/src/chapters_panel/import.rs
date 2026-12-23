use std::borrow::Cow;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use futures::channel::oneshot;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, FocusHandle, Focusable as _,
    Render, SharedString, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_document::LineId;
use hikari_grid_core::folds::without_override_blocks;
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, chapters_every_interval,
    chapters_from_marked_lines, parse_chapters_ogm, parse_chapters_xml,
};
use hikari_matroska::mux::{MuxError, find_mkvtoolnix, read_chapters};
use hikari_mkv_panel::chapters::{
    change_chapters, chapter_rows, chapters_in, join_chapters, names_language, snap_starts,
};
use hikari_mkv_panel::{EDIT_CHAPTERS_COMMAND, PANEL_CHAPTERS, chapters_not_changed};
use hikari_settings::WindowId;
use hikari_shell::controls::{BODY_TEXT, SpinBox, TextField};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, DialogButton,
    DialogButtonRole, DialogSpec, DocumentSessionEntity, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, HotkeyWindow, I18nHandle, LocaleDirectionExt as _, LogSeverity,
    MenuItem, OpenFileRequest, command_window, log_notice, media_session_in, program_direction,
    register_panel_menu, show_dialog,
};
use hikari_text_encoding::{suggested_encoding, utf8_from};
use serde_json::Value;

use super::{can_add, has_chapters_file, session_in, tr};
use crate::mux::{chosen_folder, error_text};
use crate::panels::in_shell_window;
use crate::window_media::{media_window, window_session};

const FROM_FILE: &str = "chapters.import_file";
const FROM_VIDEO: &str = "chapters.from_video";
const FROM_LINES: &str = "chapters.from_lines";
const EVERY_MINUTES: &str = "chapters.every_minutes";

const LARGEST_FILE: u64 = 4 * 1024 * 1024;
const FORM_WIDTH: f32 = 360.0;
const FORM_LABEL_WIDTH: f32 = 120.0;
const NS_PER_MS: u64 = 1_000_000;

type Run = fn(WindowId, Entity<DocumentSessionEntity>, &mut App);
type Available = fn(&App) -> CommandAvailability;

/// The commands of the Chapters panel's menu.
const ROWS: [(&str, &str, &str, Run, Available); 5] = [
    (
        EDIT_CHAPTERS_COMMAND,
        "matroska-mux-edit-chapters",
        "edit",
        super::editor::open,
        has_chapters_file,
    ),
    (
        FROM_FILE,
        "matroska-import-chapter-file",
        "import",
        ask_for_file,
        has_chapters_file,
    ),
    (
        FROM_VIDEO,
        "matroska-chapters-from-the-video",
        "open-video",
        from_video,
        can_add,
    ),
    (
        FROM_LINES,
        "matroska-chapters-from-marked-lines",
        "",
        from_marked_lines,
        has_chapters_file,
    ),
    (
        EVERY_MINUTES,
        "matroska-chapters-every-n-minutes",
        "",
        ask_for_interval,
        can_add,
    ),
];

pub(super) fn install(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        for (id, _, _, run, available) in ROWS {
            registry.register(CommandDescriptor::custom(id, HotkeyWindow::Global));
            registry.register_handler(id, move |_, window, cx| {
                let window = command_window(window.as_deref(), cx);
                let open = window.and_then(|window| Some((window, session_in(window, cx)?)));
                let (window, session) =
                    open.ok_or_else(|| CommandError::Execution("no open file".into()))?;
                run(window, session, cx);
                Ok(Value::Null)
            });
            registry.set_availability(id, available);
        }
    });
    register_panel_menu(cx, PANEL_CHAPTERS, |cx| {
        let row = |(id, label, icon, _, _): (&'static str, &str, &'static str, Run, Available)| {
            let item = MenuItem::literal(id, tr(label, cx));
            let item = if icon.is_empty() {
                item
            } else {
                item.icon(icon)
            };
            item.into()
        };
        ROWS.map(row).into()
    });
}

fn ask_for_file(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let Some(dialogs) = cx.try_global::<FileDialogService>() else {
        return;
    };
    let dialogs = Arc::clone(dialogs.backend());
    let request = OpenFileRequest {
        role: FileDialogRole::Custom("chapters"),
        prompt_ftl: Cow::Borrowed("matroska-import-chapter-file"),
        filters: vec![FileFilter::new(
            "matroska-chapter-files",
            ["xml", "txt", "ogm"],
        )],
        multiple: false,
        initial_dir: None,
    };
    let prompt = tr("matroska-import-chapter-file", cx);
    let done = move |outcome, cx: &mut App| match outcome {
        FileDialogOutcome::Selected(files) => {
            if let Some(file) = files.into_iter().next() {
                let language = names_language(session.read(cx));
                bring_in_when_read(
                    window,
                    session,
                    move || read_chapter_file(&file, &language),
                    cx,
                );
            }
        }
        FileDialogOutcome::Error(reason) => {
            log_notice(
                cx,
                LogSeverity::Warning,
                tr("matroska-chapters-not-read", cx),
                reason,
            );
        }
        FileDialogOutcome::Cancelled => {}
    };
    dialogs.open_files(request, PathBuf::new(), prompt, cx, Box::new(done));
}

fn read_chapter_file(file: &Path, language: &str) -> Result<ChapterSet, MuxError> {
    let unreadable = |reason: String| MuxError::Unreadable {
        file: file.to_path_buf(),
        reason,
    };
    let mut bytes = Vec::new();
    File::open(file)
        .and_then(|file| file.take(LARGEST_FILE + 1).read_to_end(&mut bytes))
        .map_err(|error| unreadable(error.to_string()))?;
    if bytes.len() as u64 > LARGEST_FILE {
        let limit = LARGEST_FILE / 1024 / 1024;
        return Err(unreadable(format!("> {limit} MiB")));
    }
    parse_chapter_file(&bytes, language)
}

/// Reads Matroska chapter XML, or else the `CHAPTER01=` text that OGM tools write.
fn parse_chapter_file(bytes: &[u8], language: &str) -> Result<ChapterSet, MuxError> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => suggested_encoding(bytes)
            .and_then(|encoding| utf8_from(bytes, &encoding))
            .map_or_else(
                || String::from_utf8_lossy(bytes).into_owned(),
                |utf8| String::from_utf8_lossy(&utf8).into_owned(),
            ),
    };
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('<') {
        parse_chapters_xml(text.as_bytes())
    } else {
        parse_chapters_ogm(text, language)
    }
}

/// The video's own chapters with their editions, or the ones playback knows when MKVToolNix can't give them.
fn from_video(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let Some(media) = window_session(cx) else {
        return;
    };
    let timeline = media.read(cx).timeline();
    let Some(video) = timeline.video_path().map(Path::to_path_buf) else {
        return;
    };
    let atoms = timeline.chapters().iter().map(|chapter| ChapterAtom {
        uid: None,
        start_ns: u64::try_from(chapter.start_ms).unwrap_or(0) * NS_PER_MS,
        end_ns: None,
        hidden: false,
        enabled: true,
        displays: vec![ChapterDisplay {
            title: chapter.title.clone(),
            language_bcp47: "und".to_owned(),
            language_legacy: None,
        }],
        children: Vec::new(),
    });
    let known = ChapterSet {
        editions: vec![ChapterEdition {
            default: true,
            atoms: atoms.collect(),
            ..ChapterEdition::default()
        }],
    };
    let folder = chosen_folder(cx);
    let read = move || {
        let whole = find_mkvtoolnix(folder.as_deref(), None)
            .and_then(|tools| read_chapters(&tools, &video, None));
        Ok(whole.ok().filter(|set| !set.is_empty()).unwrap_or(known))
    };
    bring_in_when_read(window, session, read, cx);
}

fn from_marked_lines(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let open = session.read(cx);
    let own_line = |id: LineId| {
        let native = open.parts().native.as_ref();
        native.is_none_or(|native| native.format().lock_of(id).is_none())
    };
    let lines: Vec<(LineId, i64, String, String)> = open
        .document()
        .lines()
        .filter(|line| own_line(line.id) && is_chapter_marker(&line.effect))
        .map(|line| {
            let text = without_override_blocks(&line.text);
            let text = String::from_utf8_lossy(&text).replace("\\N", " ");
            let text = text.replace("\\n", " ").replace("\\h", " ");
            let effect = String::from_utf8_lossy(&line.effect).into_owned();
            (
                line.id,
                line.start.value.microseconds() / 1000,
                effect,
                text,
            )
        })
        .collect();
    let marked: Vec<_> = lines
        .iter()
        .map(|(_, start, effect, text)| (*start, effect.as_str(), text.as_str()))
        .collect();
    let mut set = chapters_from_marked_lines(&marked, &names_language(open));
    snap_to_frames(&mut set, cx);
    let ids = lines.into_iter().map(|(id, ..)| id).collect();
    bring_in(window, session, set, ids, cx);
}

fn is_chapter_marker(effect: &[u8]) -> bool {
    let effect = String::from_utf8_lossy(effect).to_ascii_lowercase();
    let marker = effect.split_whitespace().next();
    matches!(marker, Some("chapter" | "chptr"))
}

fn snap_to_frames(set: &mut ChapterSet, cx: &App) {
    if let Some(start_of) = snap_start_in(media_window(cx), cx) {
        snap_starts(set, start_of);
    }
}

/// Gives the start of the frame that the window's video shows at a millisecond.
pub(super) fn snap_start_in(
    window: WindowId,
    cx: &App,
) -> Option<impl Fn(i64) -> Option<i64> + use<>> {
    let timeline = media_session_in(window, cx)?.read(cx).timeline().clone();
    timeline.video()?;
    Some(move |ms| {
        let frame = timeline.frame_at_ms(ms)?;
        timeline.ms_at_frame(frame)
    })
}

struct IntervalForm {
    minutes: Entity<SpinBox>,
    names: Entity<InputState>,
}

impl IntervalForm {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut args = FluentArgs::new();
        args.set("arg1", "{n}");
        let i18n = cx.global::<I18nHandle>().0.clone();
        let pattern = i18n
            .read(cx)
            .runtime()
            .format("matroska-mux-chapter-number", &args);
        let label = tr("matroska-chapters-minutes", cx);
        Self {
            minutes: cx.new(|cx| {
                let mut minutes = SpinBox::new(5, 1, 600, window, cx);
                minutes.set_aria_label(label, cx);
                minutes
            }),
            names: cx.new(|cx| InputState::new(window, cx).default_value(pattern)),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.names.read(cx).focus_handle(cx)
    }
}

impl Render for IntervalForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        let row = |label: SharedString| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
                .child(div().w(px(FORM_LABEL_WIDTH)).flex_none().child(label))
        };
        let names = tr("matroska-chapters-names", cx);
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(FORM_WIDTH))
            .text_size(px(BODY_TEXT))
            .child(row(tr("matroska-chapters-minutes", cx)).child(self.minutes.clone()))
            .child(
                row(names.clone()).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextField::new("chapter-names", &self.names).aria_label(names)),
                ),
            )
            .child(
                div()
                    .text_color(hikari_shell::colour_to_rgba(
                        hikari_shell::active_theme(cx).roles.muted(),
                    ))
                    .child(tr("matroska-chapters-names-help", cx)),
            )
    }
}

fn ask_for_interval(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    in_shell_window(window, cx, move |_, gpui_window, cx| {
        let form = cx.new(|cx| IntervalForm::new(gpui_window, cx));
        let focus = form.read(cx).focus_handle(cx);
        let spec = DialogSpec::new(EVERY_MINUTES, "matroska-chapters-every-n-minutes")
            .body(form.clone())
            .buttons(vec![
                button("add", "matroska-chapters-add", DialogButtonRole::Primary),
                button("cancel", "matroska-cancel", DialogButtonRole::Cancel),
            ])
            .initial_focus(focus)
            .on_close(move |button, cx| {
                if button == Some("add") {
                    let form = form.read(cx);
                    let minutes = form.minutes.read(cx);
                    let minutes = minutes.typed_value(cx).unwrap_or_else(|| minutes.value());
                    let names = form.names.read(cx).value().to_string();
                    every_minutes(window, session, minutes, &names, cx);
                }
            });
        show_dialog(gpui_window, cx, spec);
    });
}

fn every_minutes(
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    minutes: i64,
    names: &str,
    cx: &mut App,
) {
    crate::window_media::for_window(window, cx, |cx| {
        let length = window_session(cx).and_then(|media| {
            let timeline = media.read(cx).timeline();
            let last = timeline.video()?.frame_count - 1;
            timeline.frame_bounds_ms(last).map(|(_, end)| end)
        });
        let length = u64::try_from(length.unwrap_or(0)).unwrap_or(0);
        let interval = u64::try_from(minutes.max(1)).unwrap_or(1) * 60_000;
        let language = names_language(session.read(cx));
        let mut set = chapters_every_interval(length, interval, names, &language);
        snap_to_frames(&mut set, cx);
        bring_in(window, session, set, Vec::new(), cx);
    });
}

const fn button(id: &'static str, label: &'static str, role: DialogButtonRole) -> DialogButton {
    DialogButton {
        id: Cow::Borrowed(id),
        label_ftl: Cow::Borrowed(label),
        role,
    }
}

fn bring_in_when_read(
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    read: impl FnOnce() -> Result<ChapterSet, MuxError> + Send + 'static,
    cx: &mut App,
) {
    static LATEST: AtomicU64 = AtomicU64::new(0);
    let this = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    let (done, chapters) = oneshot::channel();
    thread::spawn(move || {
        let _ = done.send(read());
    });
    cx.spawn(async move |cx| {
        let Ok(chapters) = chapters.await else {
            return;
        };
        cx.update(|cx| {
            let still_shown = session_in(window, cx).as_ref() == Some(&session);
            if !still_shown || LATEST.load(Ordering::Relaxed) != this {
                return;
            }
            match chapters {
                Ok(set) => bring_in(window, session, set, Vec::new(), cx),
                Err(why) => {
                    let (title, why) = (tr("matroska-chapters-not-read", cx), error_text(&why, cx));
                    log_notice(cx, LogSeverity::Warning, title, why);
                }
            }
        });
    })
    .detach();
}

/// Puts `set` in the open file, and first asks what becomes of the chapters it has.
fn bring_in(
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    set: ChapterSet,
    lines: Vec<LineId>,
    cx: &mut App,
) {
    if set.is_empty() {
        let title = tr("matroska-no-chapters-found", cx);
        log_notice(cx, LogSeverity::Info, title, "");
        return;
    }
    let open = chapters_in(session.read(cx));
    let count = open.map_or(0, |set| chapter_rows(&set).len());
    if count == 0 {
        put_in(window, &session, |_| set, lines, cx);
        return;
    }
    let message = counted("matroska-file-has-chapters", count, cx);
    in_shell_window(window, cx, move |_, gpui_window, cx| {
        let spec = DialogSpec::new("chaptersJoin", "matroska-chapters-already-here")
            .message(message)
            .buttons(vec![
                button(
                    "join",
                    "matroska-chapters-keep-both",
                    DialogButtonRole::Primary,
                ),
                button(
                    "replace",
                    "matroska-chapters-replace",
                    DialogButtonRole::Danger,
                ),
                button("cancel", "matroska-cancel", DialogButtonRole::Cancel),
            ])
            .on_close(move |button, cx| match button {
                Some("join") => {
                    let join = |open: &ChapterSet| join_chapters(open, set);
                    put_in(window, &session, join, lines, cx);
                }
                Some("replace") => put_in(window, &session, |_| set, lines, cx),
                _ => {}
            });
        show_dialog(gpui_window, cx, spec);
    });
}

fn put_in(
    window: WindowId,
    session: &Entity<DocumentSessionEntity>,
    joined: impl FnOnce(&ChapterSet) -> ChapterSet,
    lines: Vec<LineId>,
    cx: &mut App,
) {
    let name = tr("matroska-import-chapters", cx);
    match change_chapters(session, &name, |set| *set = joined(set), cx) {
        Err(why) => chapters_not_changed(&why, cx),
        Ok(()) if !lines.is_empty() => offer_to_delete(window, session.clone(), lines, cx),
        Ok(()) => {}
    }
}

fn offer_to_delete(
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    lines: Vec<LineId>,
    cx: &mut App,
) {
    let message = counted("matroska-chapters-delete-marked-lines", lines.len(), cx);
    in_shell_window(window, cx, move |_, gpui_window, cx| {
        let spec = DialogSpec::new("chapterLines", "matroska-chapters-from-marked-lines")
            .message(message)
            .buttons(vec![
                button("delete", "matroska-delete-lines", DialogButtonRole::Danger),
                button("keep", "matroska-keep-lines", DialogButtonRole::Cancel),
            ])
            .on_close(move |button, cx| {
                if button == Some("delete") {
                    let name = tr("matroska-delete-lines", cx);
                    super::delete_lines(&session, &name, &lines, cx);
                }
            });
        show_dialog(gpui_window, cx, spec);
    });
}

fn counted(id: &str, count: usize, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count);
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    i18n.format(id, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chapter_file_is_read_as_xml_or_ogm_text_in_its_own_encoding() {
        let xml = "\u{feff}<?xml version=\"1.0\"?>\n<Chapters><EditionEntry><ChapterAtom>\
            <ChapterTimeStart>00:01:30.090000000</ChapterTimeStart><ChapterDisplay>\
            <ChapterString>オープニング</ChapterString><ChapLanguageIETF>ja</ChapLanguageIETF>\
            </ChapterDisplay></ChapterAtom></EditionEntry></Chapters>";
        let ogm = "CHAPTER01=00:00:00.000\nCHAPTER01NAME=Wstęp\nCHAPTER02=00:01:30.090\n\
            CHAPTER02NAME=Czołówka\n";
        let wide = |text: &str| {
            let units = text.encode_utf16().flat_map(u16::to_le_bytes);
            [&[0xff, 0xfe][..], &units.collect::<Vec<_>>()].concat()
        };
        let read = |bytes: &[u8]| {
            let set = parse_chapter_file(bytes, "pl").unwrap();
            let rows = chapter_rows(&set).into_iter();
            rows.map(|row| (row.start_ms, row.name.unwrap()))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(xml.as_bytes()), [(90_090, "オープニング".to_owned())]);
        let named = [(0, "Wstęp".to_owned()), (90_090, "Czołówka".to_owned())];
        assert_eq!(read(ogm.as_bytes()), named);
        assert_eq!(read(&wide(ogm)), named);
    }
}
