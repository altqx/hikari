use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{App, SharedString};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::LineId;
use hikari_hss_session::{HSS_EXTENSION, open_hss_file};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
pub(crate) use hikari_shell::shown_lines;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, LogNoticeRequest, LogSeverity, MenuItem, OpenFileRequest,
    PickRequest, QuickPickItem, TRANSLATION_MATCHING_SUBMENU, WorkspaceHandle,
    active_session_entity, pick_from, post_notice, register_submenu_provider, shell_window_of, tr,
};
use hikari_subtitle::SubtitleFormat;
use hikari_text_encoding::read_legacy_text_file;
use hikari_tools::translation_mode::{TranslationMove, move_translation, paste_translation};
use hikari_workspace::nearest_project_root;
use serde_json::json;

use crate::minor_dialogs::{NOTHING_CHANGED, run_edit};
use crate::translation_panel::{
    TranslationModeChange, translation_mode_available, translation_mode_changed,
};

pub const PASTE_TRANSLATION_COMMAND_ID: &str = "GRID_PASTE_TRANSLATION";
pub const TRANSLATION_MATCHING_COMMAND_ID: &str = "GRID_TRANSLATION_DIALOG";
const TITLE: &str = "grid-translation-matching";
const ORIGINAL: &str = "translation-original";
const TRANSLATION: &str = "translation-translation";

fn plain_text_target(cx: &App) -> bool {
    active_session_entity(cx)
        .is_some_and(|s| s.read(cx).document().parts().format == SubtitleFormat::PlainText)
}

pub fn can_shift_translation(cx: &App) -> bool {
    active_session_entity(cx)
        .is_some_and(|s| s.read(cx).document().script_info(b"TLMode Showtl") == Some(b"Yes"))
}

fn target_folder(cx: &App) -> Option<PathBuf> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let destination = ws.destination(ws.active_document()?)?;
    destination.parent().map(Path::to_path_buf)
}

struct TranslationText {
    text: String,
    extension: String,
}

/// A `.hss` gives its Lines, included ones too, as ASS.
fn read_translation(path: &Path) -> Option<TranslationText> {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !extension.eq_ignore_ascii_case(HSS_EXTENSION) {
        let text = read_legacy_text_file(path)?;
        return Some(TranslationText { text, extension });
    }
    let bytes = std::fs::read(path).ok()?;
    let loaded = open_hss_file(&bytes, path, nearest_project_root(path).as_deref());
    let ass = encode_ass(&loaded.document, SaveOptions::default());
    Some(TranslationText {
        text: String::from_utf8(ass).ok()?,
        extension: "ass".to_owned(),
    })
}

/// Pastes a subtitle or text file's lines as the translation of the active file's lines.
pub fn paste_translation_file(path: &Path, cx: &mut App) -> bool {
    if !translation_mode_available(cx) {
        return false;
    }
    let Some(session) = active_session_entity(cx) else {
        return false;
    };
    let Some(TranslationText { text, extension }) = read_translation(path) else {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (title, message) = crate::with_app_i18n(cx, |rt| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name));
            (
                rt.get("translation-paste-translation").into_owned(),
                rt.format("translation-could-not-open-nothing-was", &args),
            )
        });
        post_notice(
            cx,
            LogNoticeRequest::new(LogSeverity::Error, title, message),
        );
        return false;
    };
    let visible = shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
    let pasted = session.update(cx, |doc, cx| {
        doc.update_session(cx, |s| {
            let visible = visible.as_ref().map(|v| v as &dyn Fn(LineId) -> bool);
            paste_translation(s, text.as_bytes(), extension.as_bytes(), visible).is_ok()
        })
    });
    if pasted {
        translation_mode_changed(TranslationModeChange::Pasted, cx);
    }
    pasted
}

pub fn shift_translation(mv: TranslationMove, cx: &mut App) -> bool {
    let Some(session) = active_session_entity(cx) else {
        return false;
    };
    let visible = shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
    run_edit(TITLE, NOTHING_CHANGED, &session, cx, |session| {
        let visible = visible.as_ref().map(|v| v as &dyn Fn(LineId) -> bool);
        move_translation(session, mv, visible)
    })
}

fn choose_translation_file(cx: &mut App) -> Result<(), CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = target_folder(cx).unwrap_or_default();
    let prompt: SharedString = crate::with_app_i18n(cx, |rt| {
        rt.get("translation-choose-subtitle-file").into_owned()
    })
    .into();
    let request = OpenFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: Cow::Borrowed("translation-choose-subtitle-file"),
        filters: vec![FileFilter::new(
            "translation-subtitle-files-ass-srt-sub",
            ["hss", "ass", "srt", "sub", "txt"],
        )],
        multiple: false,
    };
    backend.open_files(
        request,
        initial_dir,
        prompt,
        cx,
        Box::new(|outcome, cx| {
            if let FileDialogOutcome::Selected(paths) = outcome
                && let Some(path) = paths.first()
            {
                paste_translation_file(path, cx);
            }
        }),
    );
    Ok(())
}

/// Registers `GRID_PASTE_TRANSLATION` and `GRID_TRANSLATION_DIALOG` with qt-final's availability.
pub fn register_translation_matching_commands(reg: &mut CommandRegistry) {
    reg.register_handler(PASTE_TRANSLATION_COMMAND_ID, |args, _window, cx| {
        if !translation_mode_available(cx) {
            return Err(CommandError::Execution(
                "Paste translation needs a saved ASS file".into(),
            ));
        }
        if let Some(file) = args.get("file").and_then(serde_json::Value::as_str) {
            let pasted = paste_translation_file(Path::new(file), cx);
            return Ok(json!({ "pasted": pasted }));
        }
        choose_translation_file(cx)?;
        Ok(json!({ "picker": true }))
    });
    reg.set_availability(PASTE_TRANSLATION_COMMAND_ID, |cx| {
        if translation_mode_available(cx) {
            CommandAvailability::Enabled
        } else if plain_text_target(cx) {
            CommandAvailability::Disabled(Some("translation-translation-needs-an-ass-file"))
        } else {
            CommandAvailability::Disabled(None)
        }
    });

    reg.register_handler(TRANSLATION_MATCHING_COMMAND_ID, |args, window, cx| {
        if !can_shift_translation(cx) {
            return Ok(json!({ "opened": false }));
        }
        if let Some(mv) = args
            .get("move")
            .and_then(serde_json::Value::as_u64)
            .and_then(translation_move)
        {
            return Ok(json!({ "moved": shift_translation(mv, cx) }));
        }
        let window = window.and_then(|w| shell_window_of(w.window_handle().window_id(), cx));
        pick_move(window, cx);
        Ok(json!({ "opened": true }))
    });
    reg.set_availability(TRANSLATION_MATCHING_COMMAND_ID, |cx| {
        if can_shift_translation(cx) {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
}

fn translation_move(mode: u64) -> Option<TranslationMove> {
    Some(match mode {
        0 => TranslationMove::DeleteTranslationLine,
        1 => TranslationMove::JoinTranslation,
        2 => TranslationMove::AddOriginalLine,
        3 => TranslationMove::AddTranslationLine,
        4 => TranslationMove::JoinOriginal,
        5 => TranslationMove::DeleteOriginalLine,
        _ => return None,
    })
}

const MOVES: [(u64, &str, &str, &str); 6] = [
    (
        2,
        ORIGINAL,
        "translation-add-line",
        "translation-a-blank-line-before-the-11cb1d2d",
    ),
    (
        4,
        ORIGINAL,
        "translation-join-lines",
        "translation-joins-the-selected-line-with-eb842ff7",
    ),
    (
        5,
        ORIGINAL,
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-44dab858",
    ),
    (
        3,
        TRANSLATION,
        "translation-add-line",
        "translation-a-blank-line-before-the-0cd0ed9a",
    ),
    (
        1,
        TRANSLATION,
        "translation-join-lines",
        "translation-joins-the-selected-line-with-15047200",
    ),
    (
        0,
        TRANSLATION,
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-9eb70e2e",
    ),
];

/// Fills the Grid menu's Translation matching submenu.
pub(crate) fn register_translation_matching_menu(cx: &mut App) {
    register_submenu_provider(cx, TRANSLATION_MATCHING_SUBMENU, |cx| {
        let rows_of = |side: &'static str| {
            let rows = MOVES.iter().filter(move |(_, of, _, _)| *of == side);
            let rows = rows.map(|(mv, _, label, hint)| {
                MenuItem::literal(TRANSLATION_MATCHING_COMMAND_ID, tr(cx, label))
                    .args(json!({ "move": mv }))
                    .tooltip(tr(cx, hint))
                    .without_icon_and_shortcut()
                    .into()
            });
            std::iter::once(MenuItem::heading(side)).chain(rows)
        };
        rows_of(ORIGINAL)
            .chain([MenuItem::Separator])
            .chain(rows_of(TRANSLATION))
            .collect()
    });
}

fn pick_move(window: Option<WindowId>, cx: &mut App) {
    let items = MOVES.iter().map(|(mv, side, label, hint)| QuickPickItem {
        group: Some(tr(cx, side).into()),
        detail: tr(cx, hint).into(),
        ..QuickPickItem::new(mv.to_string(), tr(cx, label))
    });
    let request = PickRequest {
        asker: "translationMatching",
        title: tr(cx, TITLE).into(),
        items: items.collect(),
        window,
        ..PickRequest::default()
    };
    let chosen = |id: Option<String>, cx: &mut App| {
        let mv = id.and_then(|id| id.parse().ok()).and_then(translation_move);
        if let Some(mv) = mv {
            shift_translation(mv, cx);
        }
    };
    pick_from(request, chosen, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_document::DocumentSession;

    #[test]
    fn a_hss_translation_gives_its_lines_and_included_ones_but_no_comments_or_keys() {
        let dir = std::env::temp_dir().join(format!("hikari-hss-paste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".hikari")).unwrap();
        std::fs::write(
            dir.join("op.hss"),
            "HikariSub Source 1\nseed: b2b3c4d5\n\n@c2b3c4d5 0 1\nstyle: Default\n> Song\n",
        )
        .unwrap();
        let file = dir.join("ep01.hss");
        std::fs::write(
            &file,
            "HikariSub Source 1\nseed: a2b3c4d5\ninclude: op.hss\n\n[style Default]\nfont: 72 Sarabun\n\n\
             @k3m5x2qa 3 5\nstyle: Default\nspeaker: Mika\n> Where to?\\NTell me.\n\n\
             @m3m5x2qa 5 6\nstyle: Default\ncomment\n> TODO\n\n\
             @p7d4n2ce 6 7\nstyle: Default\n> The temple, now.\n",
        )
        .unwrap();

        let read = read_translation(&file).unwrap();
        let script = "[Script Info]\n\n[Events]\n\
             Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,A\n\
             Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,B\n\
             Dialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,,C\n";
        let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
        let (text, extension) = (read.text.as_bytes(), read.extension.as_bytes());
        paste_translation(&mut session, text, extension, None).unwrap();
        let pasted: Vec<_> = session
            .document()
            .lines()
            .map(|line| String::from_utf8_lossy(line.translation()).into_owned())
            .collect();
        assert_eq!(pasted, ["Song", "Where to?\\NTell me.", "The temple, now."]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
