mod columns;
mod kanji_timer;
mod karaoke_check;
mod kit;
mod line_speaker;
mod lyrics_import;
mod mkv_import;
mod remove_tags;
mod set_new_fps;
mod split_every;
mod text_import;

use gpui::{App, BorrowAppContext as _, Entity};
use hikari_document::{DocumentId, DocumentSession};
use hikari_grid_core::LegacyTimebase;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, DocumentSessionEntity,
    HotkeyWindow, MediaSessionHandle, SettingsHandle, WorkspaceHandle, inline_bar_order,
    register_inline_bar_source, register_unapplied_work, require_command_window,
};
use serde_json::{Value, json};

pub(crate) use kit::{NOTHING_CHANGED, accepted, run_edit};
pub use lyrics_import::lyrics_problem_text;
pub use mkv_import::{MediaHelperPath, begin_mkv_import};
pub use remove_tags::{REMOVE_TAGS_PANEL_NAME, RemoveTagsPanelRegistration};
pub(crate) use text_import::choose_file;

pub const SPLIT_EVERY_COMMAND_ID: &str = "GRID_SPLIT_EVERY_N";
pub const LINE_SPEAKER_COMMAND_ID: &str = "grid.line_speaker";
pub const REMOVE_TAGS_COMMAND_ID: &str = "GLOBAL_REMOVE_TAGS";
pub const CHECK_KARAOKE_COMMAND_ID: &str = "GLOBAL_CHECK_KARAOKE";
pub const KANJI_TIMER_COMMAND_ID: &str = "GLOBAL_KANJI_TIMER";
pub const IMPORT_TEXT_COMMAND_ID: &str = "GLOBAL_IMPORT_TEXT";
pub const IMPORT_LYRICS_COMMAND_ID: &str = "GLOBAL_IMPORT_LYRICS";
pub const SUBS_FROM_MKV_COMMAND_ID: &str = "GRID_SUBS_FROM_MKV";
pub const SET_NEW_FPS_COMMAND_ID: &str = "GRID_SET_NEW_FPS";
pub const COPY_COLUMNS_COMMAND_ID: &str = "GRID_COPY_COLUMNS";
pub const PASTE_COLUMNS_COMMAND_ID: &str = "GRID_PASTE_COLUMNS";

pub(crate) fn active_session(
    shell: WindowId,
    cx: &App,
) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = ws.active_in(shell)?;
    Some((id, ws.session_entity(id)?))
}

pub(crate) fn with_active_session<R>(
    shell: WindowId,
    cx: &App,
    f: impl FnOnce(&DocumentSession) -> R,
) -> Option<R> {
    let (_, entity) = active_session(shell, cx)?;
    Some(f(entity.read(cx).session()))
}

pub(crate) fn setting_text(id: &str, shell: WindowId, cx: &App) -> String {
    cx.try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).text(id, shell))
        .unwrap_or_default()
}

pub(crate) fn video_timebase(cx: &App) -> Option<LegacyTimebase> {
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    LegacyTimebase::from_frame_starts(media.timeline().timecodes())
}

fn active_shell(cx: &App) -> Option<WindowId> {
    Some(
        cx.try_global::<WorkspaceHandle>()?
            .0
            .read(cx)
            .active_window(),
    )
}

fn require_selection(cx: &App) -> CommandAvailability {
    let selected = |shell| with_active_session(shell, cx, |s| !s.selection().selected.is_empty());
    if active_shell(cx).and_then(selected).unwrap_or(false) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some("grid-select-a-line-first"))
    }
}

fn require_open_document(cx: &App) -> CommandAvailability {
    if active_shell(cx).is_some_and(|shell| active_session(shell, cx).is_some()) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(Some("main-window-open-a-file-first"))
    }
}

fn require_text_to_paste(cx: &App) -> CommandAvailability {
    let has_text = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .is_some_and(|text| !text.trim().is_empty());
    match require_selection(cx) {
        CommandAvailability::Enabled if !has_text => {
            CommandAvailability::Disabled(Some("grid-the-clipboard-has-no-text"))
        }
        availability => availability,
    }
}

fn require_line_details(cx: &App) -> CommandAvailability {
    let keeps = |shell| with_active_session(shell, cx, |s| s.document().keeps_line_details());
    if active_shell(cx).and_then(keeps).unwrap_or(false) {
        require_selection(cx)
    } else {
        CommandAvailability::Hidden
    }
}

/// Registers the command handlers that open the minor editing dialogs.
pub fn register_minor_dialogs(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    register_unapplied_work(kanji_timer::AcceptedTiming, cx);
    type Opener = (
        &'static str,
        fn(WindowId, &mut App),
        fn(&App) -> CommandAvailability,
    );
    let openers: [Opener; 8] = [
        (
            COPY_COLUMNS_COMMAND_ID,
            columns::open_copy,
            require_selection,
        ),
        (
            PASTE_COLUMNS_COMMAND_ID,
            columns::open_paste,
            require_text_to_paste,
        ),
        (
            SET_NEW_FPS_COMMAND_ID,
            set_new_fps::open,
            require_open_document,
        ),
        (SPLIT_EVERY_COMMAND_ID, split_every::open, require_selection),
        (
            LINE_SPEAKER_COMMAND_ID,
            line_speaker::open,
            require_line_details,
        ),
        (
            REMOVE_TAGS_COMMAND_ID,
            remove_tags::show,
            require_open_document,
        ),
        (
            CHECK_KARAOKE_COMMAND_ID,
            karaoke_check::open,
            require_open_document,
        ),
        (
            KANJI_TIMER_COMMAND_ID,
            kanji_timer::open,
            require_open_document,
        ),
    ];
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for (id, open, availability) in openers {
            reg.register_handler(id, move |_args: &Value, window, cx| {
                open(require_command_window(window.as_deref(), cx)?, cx);
                Ok::<_, CommandError>(json!({ "dialog": id }))
            });
            reg.set_availability(id, availability);
        }
        type FileOpener = (
            fn(std::path::PathBuf, WindowId, &mut App),
            fn(WindowId, &mut App),
        );
        let importers: [(&'static str, FileOpener); 2] = [
            (
                IMPORT_TEXT_COMMAND_ID,
                (text_import::open_path, text_import::pick_and_open),
            ),
            (
                IMPORT_LYRICS_COMMAND_ID,
                (lyrics_import::open_path, lyrics_import::pick_and_open),
            ),
        ];
        for (id, (open_path, pick)) in importers {
            reg.register_handler(id, move |args: &Value, window, cx| {
                let shell = require_command_window(window.as_deref(), cx)?;
                match args.get("file").and_then(Value::as_str) {
                    Some(file) if !file.is_empty() => open_path(file.into(), shell, cx),
                    _ => pick(shell, cx),
                }
                Ok(json!({ "dialog": id }))
            });
        }
        reg.register_handler(SUBS_FROM_MKV_COMMAND_ID, |args: &Value, window, cx| {
            let shell = require_command_window(window.as_deref(), cx)?;
            mkv_import::begin(args, shell, cx);
            Ok(json!({ "dialog": SUBS_FROM_MKV_COMMAND_ID }))
        });
        reg.set_availability(SUBS_FROM_MKV_COMMAND_ID, mkv_import::availability);
        reg.register(CommandDescriptor::custom(
            mkv_import::CANCEL_COMMAND_ID,
            HotkeyWindow::Global,
        ));
        reg.register_handler(mkv_import::CANCEL_COMMAND_ID, |_args, _window, cx| {
            mkv_import::cancel(cx);
            Ok(Value::Null)
        });
    });
    register_inline_bar_source(inline_bar_order::MKV_PROGRESS, mkv_import::progress_bar, cx);
}
