mod import;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Entity, Global, SharedString};
use hikari_document::{Command, LineId, NativeSource};
use hikari_i18n::FluentArgs;
use hikari_mkv_panel::chapters::{
    Added, ChaptersNotChanged, add_chapter, can_hold_chapters, change_chapters, chapter_rows,
    chapter_source, chapters_in, names_language, same_source,
};
use hikari_mkv_panel::{
    ADD_CHAPTER_COMMAND, ChapterVideo, ChaptersPanelRegistration, chapters_not_changed,
};
use hikari_panel_video::{ChapterMark, mark_chapters};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionChanged,
    DocumentSessionEntity, I18nHandle, LogSeverity, Need, PanelRegistrationStore,
    WindowDocumentChanged, WorkspaceHandle, command_window, log_notice, needs_met,
};
use serde_json::{Value, json};

use crate::chapters_wiring::position_ms;
use crate::window_media::{for_window, media_window, window_video_panel};

pub(crate) fn install(cx: &mut App) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(ChaptersPanelRegistration {
            video: ChapterVideo {
                seek: Arc::new(seek),
                shown_ms: Arc::new(shown_ms),
            },
        });
    });
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(ADD_CHAPTER_COMMAND, |_, window, cx| {
            command_window(window.as_deref(), cx)
                .and_then(|window| for_window(window, cx, add_chapter_here))
                .unwrap_or_else(|| Err(CommandError::Execution("no window with a video".into())))
        });
        registry.set_availability(ADD_CHAPTER_COMMAND, can_add);
    });
    import::install(cx);
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return;
    };
    cx.subscribe(&workspace, |_, event: &WindowDocumentChanged, cx| {
        mark_chapters_of(event.window, event.session.as_ref(), cx);
    })
    .detach();
    cx.observe_new(|_: &mut DocumentSessionEntity, _, cx| {
        cx.subscribe_self(|_, event: &DocumentSessionChanged, cx| {
            if event.diff.document {
                let session = cx.entity();
                cx.defer(move |cx| mark_chapters_where_shown(&session, cx));
            }
        })
        .detach();
    })
    .detach();
}

fn seek(window: WindowId, ms: i64, cx: &mut App) {
    for_window(window, cx, |cx| {
        if let Some(video) = window_video_panel(cx) {
            video.update(cx, |video, cx| video.seek_to_ms(ms, cx));
        }
    });
}

fn shown_ms(window: WindowId, cx: &mut App) -> Option<i64> {
    let shown = for_window(window, cx, |cx| {
        needs_met(&[Need::Video], cx).then(|| i64::from(position_ms(cx)))
    });
    shown.flatten()
}

fn session_in(window: WindowId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    workspace.0.read(cx).active_session_in(window)
}

fn tr(id: &str, cx: &App) -> SharedString {
    let i18n = cx.try_global::<I18nHandle>();
    let text = i18n.map(|i18n| i18n.0.read(cx).get(id).into_owned());
    text.unwrap_or_default().into()
}

fn has_chapters_file(cx: &App) -> CommandAvailability {
    match session_in(media_window(cx), cx) {
        None => CommandAvailability::Disabled(None),
        Some(session) if !can_hold_chapters(session.read(cx)) => {
            CommandAvailability::Disabled(Some("matroska-mux-chapters-need-hss"))
        }
        Some(_) => CommandAvailability::Enabled,
    }
}

fn can_add(cx: &App) -> CommandAvailability {
    let file = has_chapters_file(cx);
    if file == CommandAvailability::Enabled && !needs_met(&[Need::Video], cx) {
        return CommandAvailability::Disabled(Some("video-open-a-video-first"));
    }
    file
}

fn delete_lines(
    session: &Entity<DocumentSessionEntity>,
    name: &str,
    lines: &[LineId],
    cx: &mut App,
) {
    let lines: BTreeSet<LineId> = lines.iter().copied().collect();
    session.update(cx, |session, cx| {
        let still_here = |id: &LineId| session.document().line(*id).is_some();
        let lines: BTreeSet<LineId> = lines.into_iter().filter(still_here).collect();
        let (name, revision) = (name.as_bytes().to_vec(), session.session().revision());
        let command = Command::new(name, revision, lines.clone(), false, |document| {
            document.remove_lines_if(|line| lines.contains(&line.id)) > 0
        });
        if session.run(command, cx).is_err() {
            let title = tr("matroska-lines-not-deleted", cx);
            log_notice(cx, LogSeverity::Warning, title, "");
        }
    });
}

fn add_chapter_here(cx: &mut App) -> Result<Value, CommandError> {
    let session = session_in(media_window(cx), cx)
        .ok_or_else(|| CommandError::Execution("no open file".into()))?;
    let ms = i64::from(position_ms(cx));
    let language = names_language(session.read(cx));
    let undo_name = tr("matroska-add-chapter", cx);
    let count = chapters_in(session.read(cx)).map_or(0, |set| chapter_rows(&set).len());
    let mut args = FluentArgs::new();
    args.set("arg1", count + 1);
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    let name = i18n.format("matroska-mux-chapter-number", &args);
    let mut added = Added::StartIsTaken;
    let changed = change_chapters(
        &session,
        &undo_name,
        |set| added = add_chapter(set, ms, name, &language),
        cx,
    );
    match changed {
        Ok(()) if added == Added::Yes => Ok(json!({ "ms": ms })),
        Ok(()) => {
            let why = if added == Added::EditionIsOrdered {
                "matroska-chapters-edition-is-ordered"
            } else {
                "matroska-chapter-starts-here-already"
            };
            log_notice(cx, LogSeverity::Info, tr(why, cx), "");
            Ok(Value::Null)
        }
        Err(why) => {
            chapters_not_changed(&why, cx);
            Err(refusal(&why))
        }
    }
}

fn refusal(why: &ChaptersNotChanged) -> CommandError {
    CommandError::Execution(format!("the chapters weren't changed: {why:?}"))
}

#[derive(Default)]
struct Marked(HashMap<WindowId, NativeSource>);

impl Global for Marked {}

fn mark_chapters_where_shown(session: &Entity<DocumentSessionEntity>, cx: &mut App) {
    let window = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
        let workspace = workspace.0.read(cx);
        workspace.window_of(workspace.document_of(session)?)
    });
    if let Some(window) = window
        && session_in(window, cx).as_ref() == Some(session)
        && !same_source(
            cx.try_global::<Marked>().and_then(|m| m.0.get(&window)),
            chapter_source(session.read(cx)).as_ref(),
        )
    {
        mark_chapters_of(window, Some(session), cx);
    }
}

fn mark_chapters_of(
    window: WindowId,
    session: Option<&Entity<DocumentSessionEntity>>,
    cx: &mut App,
) {
    let source = session.and_then(|session| chapter_source(session.read(cx)));
    let marked = &mut cx.default_global::<Marked>().0;
    match source {
        Some(source) => marked.insert(window, source),
        None => marked.remove(&window),
    };
    let chapters = session.and_then(|session| chapters_in(session.read(cx)));
    let rows = chapters.map(|set| chapter_rows(&set)).unwrap_or_default();
    let marks = rows
        .into_iter()
        .zip(1..)
        .filter(|(row, _)| !row.hidden)
        .map(|(row, number)| ChapterMark {
            number,
            start_ms: row.start_ms,
            name: row.name.map(Into::into),
        })
        .collect();
    mark_chapters(window, marks, cx);
}
