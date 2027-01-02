use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, FocusHandle, Focusable as _,
    Global, Render, SharedString, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_document::LineId;
use hikari_grid_core::folds::without_override_blocks;
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, chapters_every_interval,
    chapters_from_marked_lines, parse_chapters_ogm, parse_chapters_xml,
};
use hikari_matroska::mux::{MuxError, read_chapters};
use hikari_mkv_panel::chapters::{
    all_chapter_rows, change_chapters, chapter_rows, chapters_in, drop_empty_names, join_chapters,
    names_language, replace_chapters, replaced_by, snap_times,
};
use hikari_mkv_panel::{EDIT_CHAPTERS_COMMAND, PANEL_CHAPTERS, chapters_not_changed};
use hikari_seams::MediaTimeline;
use hikari_settings::WindowId;
use hikari_shell::controls::{BODY_TEXT, SpinBox, TextField};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, DialogButton,
    DialogButtonRole, DialogSpec, DocumentSessionEntity, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, HotkeyWindow, I18nHandle, LocaleDirectionExt as _, LogSeverity,
    MenuItem, OpenFileRequest, ToastAction, ToastButton, ToastHandle, ToastLevel, command_window,
    log_notice, media_session_in, program_direction, register_panel_menu, show_dialog, undo_button,
    undo_if_newest,
};
use hikari_text_encoding::{suggested_encoding, utf8_from};
use serde_json::Value;

use super::{can_add, has_chapters_file, session_in, tr};
use crate::mux::{chosen_folder, error_text, find_tools, on_own_thread};
use crate::panels::in_shell_window;
use crate::window_media::{for_window, window_session};

const FROM_FILE: &str = "chapters.import_file";
const FROM_VIDEO: &str = "chapters.from_video";
const FROM_LINES: &str = "chapters.from_lines";
const EVERY_MINUTES: &str = "chapters.every_minutes";

const LARGEST_FILE: u64 = 4 * 1024 * 1024;
const MOST_CHAPTERS: usize = 1000;
const FORM_WIDTH: f32 = 360.0;
const FORM_LABEL_WIDTH: f32 = 120.0;
const NS_PER_MS: u64 = 1_000_000;

type Run = fn(WindowId, Entity<DocumentSessionEntity>, &mut App);
type Available = fn(&App) -> CommandAvailability;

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

fn parse_chapter_file(bytes: &[u8], language: &str) -> Result<ChapterSet, MuxError> {
    let text = chapter_text(bytes).ok_or_else(|| MuxError::BadChapters {
        reason: "unknown text encoding".to_owned(),
    })?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('<') {
        let declared = text.strip_prefix("<?xml");
        let after_declaration = declared.and_then(|xml| xml.split_once("?>"));
        let xml = after_declaration.map_or(text, |(_, xml)| xml);
        parse_chapters_xml(xml.as_bytes())
    } else {
        parse_chapters_ogm(text, language)
    }
}

fn chapter_text(bytes: &[u8]) -> Option<String> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }
    let decode = |encoding: String| utf8_from(bytes, &encoding);
    let utf8 = declared_encoding(bytes)
        .and_then(decode)
        .or_else(|| suggested_encoding(bytes).and_then(decode))?;
    String::from_utf8(utf8).ok()
}

fn declared_encoding(xml: &[u8]) -> Option<String> {
    let head = &xml[..xml.len().min(200)];
    let head = String::from_utf8_lossy(head);
    let (declaration, _) = head.strip_prefix("<?xml")?.split_once("?>")?;
    let (_, value) = declaration.split_once("encoding")?;
    let value = value.trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    Some(value[1..].split_once(quote)?.0.to_owned())
}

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
        let whole =
            find_tools(folder.as_deref()).and_then(|tools| read_chapters(&tools, &video, None));
        Ok(whole.ok().filter(|set| !set.is_empty()).unwrap_or(known))
    };
    bring_in_when_read(window, session, read, cx);
}

struct MarkedLine {
    id: LineId,
    start_ms: i64,
    name: Option<String>,
}

fn from_marked_lines(_: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let open = session.read(cx);
    let language = names_language(open);
    let own_line = |id: LineId| {
        let native = open.parts().native.as_ref();
        native.is_none_or(|native| native.format().lock_of(id).is_none())
    };
    let timeline = window_session(cx).map(|media| media.read(cx).timeline());
    let mut set = ChapterSet::default();
    let mut lines = Vec::new();
    for line in open.document().lines().filter(|line| own_line(line.id)) {
        let text = without_override_blocks(&line.text);
        let text = String::from_utf8_lossy(&text).replace("\\N", " ");
        let text = text.replace("\\n", " ").replace("\\h", " ");
        let effect = String::from_utf8_lossy(&line.effect);
        let start = line.start.value.microseconds() / 1000;
        let mut marked = chapters_from_marked_lines(&[(start, &effect, &text)], &language);
        snap_times(&mut marked, |ms| first_shown(timeline?, ms), |_| None);
        lines.extend(chapter_rows(&marked).pop().map(|row| MarkedLine {
            id: line.id,
            start_ms: row.start_ms,
            name: row.name,
        }));
        match (set.editions.first_mut(), marked.editions.pop()) {
            (Some(edition), Some(marked)) => edition.atoms.extend(marked.atoms),
            (None, Some(marked)) => set.editions.push(marked),
            (_, None) => {}
        }
    }
    bring_in(&session, set, lines, cx);
}

fn frame_start(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let frame = timeline.frame_at_ms(ms)?;
    let (start, end) = timeline.frame_bounds_ms(frame)?;
    let is_last = frame + 1 >= timeline.timecodes().frame_count();
    let after_the_video = is_last && ms >= end;
    (!after_the_video).then_some(start)
}

fn first_shown(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let start = frame_start(timeline, ms)?;
    if start >= ms {
        return Some(start);
    }
    let next = timeline.ms_at_frame(timeline.frame_at_ms(ms)? + 1);
    next.filter(|&next| next >= ms).or(Some(start))
}

pub(super) fn nearest_start(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let start = frame_start(timeline, ms)?;
    if ms - start <= 1 {
        return Some(ms);
    }
    let next = first_shown(timeline, ms).filter(|next| (ms..=ms + 1).contains(next));
    next.or(Some(start))
}

pub(super) fn nearest_end(timeline: &MediaTimeline, ms: i64) -> Option<i64> {
    let (_, end) = timeline.frame_bounds_ms(timeline.frame_at_ms(ms)?)?;
    if (ms..=ms + 1).contains(&end) {
        return Some(end);
    }
    nearest_start(timeline, ms)
}

fn snap_to_frames(
    set: &mut ChapterSet,
    start_of: fn(&MediaTimeline, i64) -> Option<i64>,
    cx: &App,
) {
    if let Some(media) = window_session(cx) {
        let timeline = media.read(cx).timeline();
        snap_times(
            set,
            |ms| start_of(timeline, ms),
            |ms| nearest_end(timeline, ms),
        );
    }
}

pub(super) fn video_timeline_in(window: WindowId, cx: &App) -> Option<MediaTimeline> {
    let timeline = media_session_in(window, cx)?.read(cx).timeline();
    timeline.video().map(|_| timeline.clone())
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
    for_window(window, cx, |cx| {
        let length = window_session(cx).and_then(|media| {
            let timeline = media.read(cx).timeline();
            let last = timeline.video()?.frame_count - 1;
            timeline.frame_bounds_ms(last).map(|(_, end)| end)
        });
        let length = u64::try_from(length.unwrap_or(0)).unwrap_or(0);
        let interval = u64::try_from(minutes.max(1)).unwrap_or(1) * 60_000;
        let language = names_language(session.read(cx));
        let mut set = chapters_every_interval(length, interval, names, &language);
        snap_to_frames(&mut set, frame_start, cx);
        bring_in(&session, set, Vec::new(), cx);
    });
}

const fn button(id: &'static str, label: &'static str, role: DialogButtonRole) -> DialogButton {
    DialogButton {
        id: Cow::Borrowed(id),
        label_ftl: Cow::Borrowed(label),
        role,
    }
}

#[derive(Default)]
struct LatestRead(HashMap<WindowId, u64>);

impl Global for LatestRead {}

fn bring_in_when_read(
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    read: impl FnOnce() -> Result<ChapterSet, MuxError> + Send + 'static,
    cx: &mut App,
) {
    let latest = cx
        .default_global::<LatestRead>()
        .0
        .entry(window)
        .or_default();
    *latest += 1;
    let this = *latest;
    let chapters = on_own_thread(read);
    cx.spawn(async move |cx| {
        let Ok(chapters) = chapters.await else {
            return;
        };
        cx.update(|cx| {
            let still_shown = session_in(window, cx).as_ref() == Some(&session);
            if !still_shown || cx.global::<LatestRead>().0.get(&window) != Some(&this) {
                return;
            }
            match chapters {
                Ok(mut set) => {
                    for_window(window, cx, |cx| {
                        snap_to_frames(&mut set, nearest_start, cx);
                    });
                    bring_in(&session, set, Vec::new(), cx);
                }
                Err(why) => {
                    let (title, why) = (tr("matroska-chapters-not-read", cx), error_text(&why, cx));
                    log_notice(cx, LogSeverity::Warning, title, why);
                }
            }
        });
    })
    .detach();
}

fn bring_in(
    session: &Entity<DocumentSessionEntity>,
    mut set: ChapterSet,
    lines: Vec<MarkedLine>,
    cx: &mut App,
) {
    drop_empty_names(&mut set);
    if set.is_empty() {
        let title = tr("matroska-no-chapters-found", cx);
        log_notice(cx, LogSeverity::Info, title, "");
        return;
    }
    let imported = Arc::new(Imported { set, lines });
    if !refuse_too_many(&imported.set, cx) {
        put_in(session, &imported, Place::BesideTheOthers, cx);
    }
}

fn refuse_too_many(set: &ChapterSet, cx: &mut App) -> bool {
    let too_many = all_chapter_rows(set).len() > MOST_CHAPTERS;
    if too_many {
        let title = tr("matroska-chapters-not-changed", cx);
        let text = counted("matroska-too-many-chapters", MOST_CHAPTERS, cx);
        log_notice(cx, LogSeverity::Warning, title, text);
    }
    too_many
}

struct Imported {
    set: ChapterSet,
    lines: Vec<MarkedLine>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    BesideTheOthers,
    InsteadOfTheOthers,
}

fn put_in(
    session: &Entity<DocumentSessionEntity>,
    imported: &Arc<Imported>,
    place: Place,
    cx: &mut App,
) {
    let open = chapters_in(session.read(cx)).unwrap_or_default();
    let more = imported.set.clone();
    let kept = match place {
        Place::BesideTheOthers => replaced_by(&open, &more).chapters,
        Place::InsteadOfTheOthers => 0,
    };
    let (set, left_out) = if kept > 0 {
        join_chapters(&open, more)
    } else {
        (replace_chapters(&open, more), 0)
    };
    if refuse_too_many(&set, cx) {
        return;
    }
    let is_changed = set != open;
    let only_in_others = is_changed && chapter_rows(&set) == chapter_rows(&open);
    let name = tr("matroska-import-chapters", cx);
    if let Err(why) = change_chapters(session, &name, |open| *open = set, cx) {
        chapters_not_changed(&why, cx);
        return;
    }
    let added = all_chapter_rows(&imported.set).len() - left_out;
    let source_lines = lines_now_chapters(session, imported, cx).len();
    let told = [
        ("matroska-chapters-kept", kept),
        ("matroska-chapters-left-out", left_out),
        ("matroska-chapters-source-lines", source_lines),
    ];
    let told = told.into_iter().filter(|(_, count)| *count > 0);
    let mut told: Vec<String> = told.map(|(id, count)| counted(id, count, cx)).collect();
    if only_in_others {
        told.push(tr("matroska-chapters-in-another-edition", cx).to_string());
    }
    let title = if added > 0 {
        counted("matroska-chapters-added", added, cx).into()
    } else {
        name
    };
    let mut buttons = Vec::new();
    if kept > 0 {
        buttons.push(replace_button(session, imported, is_changed, cx));
    }
    if source_lines > 0 {
        buttons.push(delete_lines_button(session, imported));
    }
    if is_changed {
        buttons.push(undo_button(session, cx));
    }
    if let Some(toasts) = cx
        .try_global::<ToastHandle>()
        .map(|toasts| toasts.0.clone())
    {
        toasts.update(cx, |toasts, cx| {
            let level = ToastLevel::Success;
            toasts.push_notice_with_actions(level, title, told.join(" "), buttons, cx);
        });
    }
}

fn replace_button(
    session: &Entity<DocumentSessionEntity>,
    imported: &Arc<Imported>,
    has_step: bool,
    cx: &App,
) -> ToastButton {
    let step = session.read(cx).session().content_id();
    let (session, imported) = (session.downgrade(), Arc::clone(imported));
    let replace: ToastAction = Arc::new(move |cx: &mut App| {
        let Some(session) = session.upgrade() else {
            return;
        };
        let is_as_it_was = if has_step {
            undo_if_newest(&session, step, cx)
        } else {
            session.read(cx).session().content_id() == step
        };
        if is_as_it_was {
            put_in(&session, &imported, Place::InsteadOfTheOthers, cx);
        }
    });
    ToastButton::new("matroska-chapters-replace", Some(replace))
}

fn delete_lines_button(
    session: &Entity<DocumentSessionEntity>,
    imported: &Arc<Imported>,
) -> ToastButton {
    let (session, imported) = (session.downgrade(), Arc::clone(imported));
    let delete: ToastAction = Arc::new(move |cx: &mut App| {
        let Some(session) = session.upgrade() else {
            return;
        };
        let lines = lines_now_chapters(&session, &imported, cx);
        if !lines.is_empty() {
            let name = tr("matroska-delete-lines", cx);
            super::delete_lines(&session, &name, &lines, cx);
        }
    });
    ToastButton::new("matroska-delete-lines", Some(delete))
}

fn lines_now_chapters(
    session: &Entity<DocumentSessionEntity>,
    imported: &Imported,
    cx: &App,
) -> Vec<LineId> {
    let now = chapters_in(session.read(cx)).unwrap_or_default();
    let now = all_chapter_rows(&now);
    let is_a_chapter = |line: &&MarkedLine| {
        let mut rows = now.iter();
        rows.any(|row| row.start_ms == line.start_ms && row.name == line.name)
    };
    let lines = imported.lines.iter().filter(is_a_chapter);
    lines.map(|line| line.id).collect()
}

pub(super) fn counted(id: &str, count: usize, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count);
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    i18n.format(id, &args)
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_document::{DocumentSession, SubtitleDocument};
    use hikari_hss_session::open_hss;
    use hikari_mkv_panel::chapters::add_chapter;
    use hikari_seams::Timecodes;
    use hikari_shell::{I18nEntity, ToastHost};

    use super::*;

    #[gpui::test]
    fn an_import_joins_and_its_notice_replaces_undoes_and_deletes_lines(cx: &mut TestAppContext) {
        const SOURCE: &str = "HikariSub Source 1\n\n[style Default]\nfont: 72 Arial\n\n\
            @aaaaaaaa 1 2\nstyle: Default\n> Own\n\n@bbbbbbbb 3 4\nstyle: Default\n> Other\n\n\
            [chapter gggggggg] 1:30\nname: Old\n";
        let (session, toasts) = cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(ToastHandle(toasts.clone()));
            let document = open_hss(SOURCE.as_bytes(), None).document;
            let session = DocumentSession::new(SubtitleDocument::new(document), false);
            (cx.new(|_| DocumentSessionEntity::new(session)), toasts)
        });
        let import = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let mut set = ChapterSet::default();
                add_chapter(&mut set, 1_000, "New".to_owned(), "und");
                let line = session.read(cx).document().lines().next().expect("a line");
                let marked = MarkedLine {
                    id: line.id,
                    start_ms: 1_000,
                    name: Some("New".to_owned()),
                };
                bring_in(&session, set, vec![marked], cx);
            });
        };
        let press = |label: &str, cx: &mut TestAppContext| {
            let (id, index) = toasts.read_with(cx, |toasts, _| {
                let id = (1..)
                    .take(20)
                    .filter(|id| toasts.toast(*id).is_some())
                    .last();
                let id = id.expect("a notice");
                let buttons = &toasts.toast(id).expect("a notice").actions;
                let index = buttons.iter().position(|button| button.label_ftl == label);
                (id, index.expect("the button"))
            });
            toasts.update(cx, |toasts, cx| toasts.trigger(id, index, cx));
            cx.run_until_parked();
        };
        let held = |cx: &mut TestAppContext| {
            session.read_with(cx, |session, _| {
                let rows = chapter_rows(&chapters_in(session).expect("a .hss"));
                let names: Vec<_> = rows.into_iter().filter_map(|row| row.name).collect();
                (names.join(" "), session.document().lines().count())
            })
        };
        let is = |names: &str, lines: usize| (names.to_owned(), lines);
        const UNDO: &str = "main-window-undo-from-notice";
        const REPLACE: &str = "matroska-chapters-replace";

        import(cx);
        assert_eq!(held(cx), is("New Old", 2));
        press(REPLACE, cx);
        assert_eq!(held(cx), is("New", 2));
        press(UNDO, cx);
        assert_eq!(held(cx), is("Old", 2));

        import(cx);
        press("matroska-delete-lines", cx);
        assert_eq!(held(cx), is("New Old", 1));
        session.update(cx, |session, cx| {
            session.undo(cx);
            session.undo(cx)
        });

        import(cx);
        session.update(cx, |session, cx| {
            let line = session.document().lines().next().expect("a line").id;
            session.edit_draft_text(line, b"Typed since".to_vec(), cx);
            session.commit_draft(cx);
        });
        press(REPLACE, cx);
        assert_eq!(held(cx), is("New Old", 2), "a newer step is kept");
    }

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

        let latin2 = b"<?xml version='1.0' encoding='ISO-8859-2'?><Chapters><EditionEntry>\
            <ChapterAtom><ChapterTimeStart>00:00:01.0</ChapterTimeStart><ChapterDisplay>\
            <ChapterString>\xa3\xf3d\xbc</ChapterString></ChapterDisplay></ChapterAtom>\
            </EditionEntry></Chapters>";
        assert_eq!(read(latin2), [(1_000, "\u{141}\u{f3}d\u{17a}".to_owned())]);
        let no_time = xml.replace("00:01:30.090000000", "00:01:30,090");
        assert!(parse_chapter_file(no_time.as_bytes(), "pl").is_err());
    }

    #[test]
    fn a_marked_line_gets_its_first_frame_and_a_file_its_own() {
        let mut timeline = MediaTimeline::new();
        timeline.set_timecodes(Timecodes::cfr(25, 1, 100));
        let starts = |ms| {
            [first_shown, nearest_start, frame_start].map(|start| start(&timeline, ms).unwrap())
        };
        assert_eq!(starts(60), [80, 40, 40]);
        assert_eq!(starts(80), [80, 80, 80]);
        assert_eq!(starts(79), [80, 80, 40]);
        assert_eq!(starts(81), [120, 81, 80]);
        assert_eq!(starts(3_990), [3_960, 3_960, 3_960]);
        assert_eq!(nearest_end(&timeline, 3_999), Some(4_000));
        assert_eq!(nearest_end(&timeline, 3_998), Some(3_960));
        assert_eq!(nearest_end(&timeline, 60), Some(40));
        for start in [first_shown, nearest_start, frame_start] {
            assert_eq!(start(&timeline, 4_000), None);
            assert_eq!(start(&timeline, 720_000), None);
        }

        timeline.set_timecodes(Timecodes::cfr(24_000, 1_001, 100));
        for start in [42, 83, 125, 167] {
            assert_eq!(nearest_start(&timeline, start), Some(start));
        }
    }
}
