use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Entity};
use hikari_i18n::FluentArgs;
use hikari_mkv_panel::chapters::{
    ChaptersNotChanged, add_chapter, change_chapters, chapter_rows, chapters_in, names_language,
};
use hikari_mkv_panel::{ADD_CHAPTER_COMMAND, ChaptersPanelRegistration, chapters_not_changed};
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

/// Adds the Chapters panel, "Add chapter here" and the open `.hss`'s chapters on the seek bar.
pub(crate) fn install(cx: &mut App) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(ChaptersPanelRegistration {
            seek: Arc::new(seek),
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

fn session_in(window: WindowId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    workspace.0.read(cx).active_session_in(window)
}

fn can_add(cx: &App) -> CommandAvailability {
    let Some(session) = session_in(media_window(cx), cx) else {
        return CommandAvailability::Disabled(None);
    };
    if chapters_in(session.read(cx)).is_none() {
        CommandAvailability::Disabled(Some("matroska-mux-chapters-need-hss"))
    } else if needs_met(&[Need::Video], cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some("video-open-a-video-first"))
    }
}

fn add_chapter_here(cx: &mut App) -> Result<Value, CommandError> {
    let session = session_in(media_window(cx), cx)
        .ok_or_else(|| CommandError::Execution("no open file".into()))?;
    let i18n = cx.global::<I18nHandle>().0.clone();
    let ms = i64::from(position_ms(cx));
    let language = names_language(session.read(cx));
    let (undo_name, taken) = {
        let i18n = i18n.read(cx);
        let text = |id: &str| i18n.get(id).into_owned();
        (
            text("matroska-add-chapter"),
            text("matroska-chapter-starts-here-already"),
        )
    };
    let number = i18n.read(cx).runtime();
    let name_of = |number_of: usize| {
        let mut args = FluentArgs::new();
        args.set("arg1", number_of);
        number.format("matroska-mux-chapter-number", &args)
    };
    let count = chapters_in(session.read(cx)).map_or(0, |set| chapter_rows(&set).len());
    let name = name_of(count + 1);
    let mut added = false;
    let changed = change_chapters(
        &session,
        &undo_name,
        |set| added = add_chapter(set, ms, name, &language),
        cx,
    );
    match changed {
        Ok(()) if added => Ok(json!({ "ms": ms })),
        Ok(()) => {
            log_notice(cx, LogSeverity::Info, taken, "");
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

fn mark_chapters_where_shown(session: &Entity<DocumentSessionEntity>, cx: &mut App) {
    let window = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
        let workspace = workspace.0.read(cx);
        workspace.window_of(workspace.document_of(session)?)
    });
    if let Some(window) = window
        && session_in(window, cx).as_ref() == Some(session)
    {
        mark_chapters_of(window, Some(session), cx);
    }
}

fn mark_chapters_of(
    window: WindowId,
    session: Option<&Entity<DocumentSessionEntity>>,
    cx: &mut App,
) {
    let chapters = session.and_then(|session| chapters_in(session.read(cx)));
    let rows = chapters.map(|set| chapter_rows(&set)).unwrap_or_default();
    let marks = rows
        .into_iter()
        .filter(|row| !row.hidden)
        .map(|row| ChapterMark {
            start_ms: row.start_ms,
            name: row.name.map(Into::into),
        })
        .collect();
    mark_chapters(window, marks, cx);
}
