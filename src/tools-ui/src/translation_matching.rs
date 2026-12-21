use std::{
    borrow::Cow,
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Point, Render, SharedString, Size, Styled as _, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div, px,
};
use hikari_document::LineId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionEntity, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, I18nEntity, I18nHandle, LastDirMemory,
    LocaleChanged, OpenFileRequest, ToastHandle, ToastLevel, WorkspaceHandle, active_theme,
    colour_to_rgba,
};
use hikari_subtitle::SubtitleFormat;
use hikari_text_encoding::read_legacy_text_file;
use hikari_theme::ThemeMetrics;
use hikari_tools::translation_mode::{TranslationMove, move_translation, paste_translation};
use serde_json::json;

use crate::translation_panel::translation_mode_available;

pub const PASTE_TRANSLATION_COMMAND_ID: &str = "GRID_PASTE_TRANSLATION";
pub const TRANSLATION_MATCHING_COMMAND_ID: &str = "GRID_TRANSLATION_DIALOG";
const WINDOW_SIZE: (f32, f32) = (966.0, 500.0);
const MOVE_BUTTON_MIN_WIDTH_PX: f32 = 96.0;

fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}

/// The lines the grid shows (filter passed, folded runs included); `None` means every line.
/// Paste and move skip the others, as qt-final's `shownLines` does.
pub struct ShownLines(pub fn(&App) -> Option<HashSet<LineId>>);

impl Global for ShownLines {}

fn shown_lines(cx: &App) -> Option<HashSet<LineId>> {
    cx.try_global::<ShownLines>().and_then(|s| (s.0)(cx))
}

fn plain_text_target(cx: &App) -> bool {
    active_session(cx)
        .is_some_and(|s| s.read(cx).document().parts().format == SubtitleFormat::PlainText)
}

pub fn can_shift_translation(cx: &App) -> bool {
    active_session(cx)
        .is_some_and(|s| s.read(cx).document().script_info(b"TLMode Showtl") == Some(b"Yes"))
}

fn target_folder(cx: &App) -> Option<PathBuf> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let destination = ws.destination(ws.active_document()?)?;
    destination.parent().map(Path::to_path_buf)
}

fn notify_error(text: String, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Error, text, None, cx);
        });
    }
}

/// Pastes a subtitle or text file's lines as the translation of the active file's lines.
pub fn paste_translation_file(path: &Path, cx: &mut App) -> bool {
    if !translation_mode_available(cx) {
        return false;
    }
    let Some(session) = active_session(cx) else {
        return false;
    };
    let Some(text) = read_legacy_text_file(path) else {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let message = crate::with_app_i18n(cx, |rt| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name));
            rt.format("translation-could-not-open-nothing-was", &args)
        });
        notify_error(message, cx);
        return false;
    };
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let visible = shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
    session.update(cx, |doc, cx| {
        doc.update_session(cx, |s| {
            let visible = visible.as_ref().map(|v| v as &dyn Fn(LineId) -> bool);
            paste_translation(s, text.as_bytes(), extension.as_bytes(), visible).is_ok()
        })
    })
}

pub fn shift_translation(mv: TranslationMove, cx: &mut App) -> bool {
    let Some(session) = active_session(cx) else {
        return false;
    };
    let visible = shown_lines(cx).map(|lines| move |id: LineId| lines.contains(&id));
    session.update(cx, |doc, cx| {
        doc.update_session(cx, |s| {
            let visible = visible.as_ref().map(|v| v as &dyn Fn(LineId) -> bool);
            move_translation(s, mv, visible).is_ok()
        })
    })
}

fn choose_translation_file(cx: &mut App) -> Result<(), CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = target_folder(cx)
        .or_else(|| {
            cx.try_global::<LastDirMemory>()
                .and_then(|mem| mem.directory_for(FileDialogRole::Subtitles))
                .map(PathBuf::from)
        })
        .unwrap_or_default();
    let prompt: SharedString = crate::with_app_i18n(cx, |rt| {
        rt.get("translation-choose-subtitle-file").into_owned()
    })
    .into();
    let request = OpenFileRequest {
        role: FileDialogRole::Subtitles,
        prompt_ftl: Cow::Borrowed("translation-choose-subtitle-file"),
        filters: vec![FileFilter::new(
            "translation-subtitle-files-ass-srt-sub",
            ["ass", "srt", "sub", "txt"],
        )],
        multiple: false,
        initial_dir: None,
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

    reg.register_handler(TRANSLATION_MATCHING_COMMAND_ID, |args, _window, cx| {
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
        open_translation_matching_window(cx);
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

struct MatchingWindow(WindowHandle<TranslationMatchingView>);

impl Global for MatchingWindow {}

fn open_translation_matching_window(cx: &mut App) {
    if let Some(handle) = cx.try_global::<MatchingWindow>().map(|w| w.0)
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title: SharedString = i18n
        .read(cx)
        .get("translation-translation-matching-options")
        .into_owned()
        .into();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::new(px(160.0), px(230.0)),
            size: Size::new(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)),
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: WindowKind::Floating,
        is_movable: true,
        is_resizable: true,
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| TranslationMatchingView::new(i18n, cx));
        let focus = view.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
        view
    });
    cx.spawn(async move |cx| {
        if let Ok(handle) = opening.await {
            cx.update(|cx| cx.set_global(MatchingWindow(handle)));
        }
    })
    .detach();
}

pub struct TranslationMatchingView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    _subs: Vec<Subscription>,
}

impl TranslationMatchingView {
    fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            _subs: vec![cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify())],
            i18n,
        }
    }
}

impl Focusable for TranslationMatchingView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

const MOVES: [(TranslationMove, &str, &str, &str); 6] = [
    (
        TranslationMove::AddOriginalLine,
        "translation-move-2",
        "translation-add-line",
        "translation-a-blank-line-before-the-11cb1d2d",
    ),
    (
        TranslationMove::AddTranslationLine,
        "translation-move-3",
        "translation-add-line",
        "translation-a-blank-line-before-the-0cd0ed9a",
    ),
    (
        TranslationMove::JoinOriginal,
        "translation-move-4",
        "translation-join-lines",
        "translation-joins-the-selected-line-with-eb842ff7",
    ),
    (
        TranslationMove::JoinTranslation,
        "translation-move-1",
        "translation-join-lines",
        "translation-joins-the-selected-line-with-15047200",
    ),
    (
        TranslationMove::DeleteOriginalLine,
        "translation-move-5",
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-44dab858",
    ),
    (
        TranslationMove::DeleteTranslationLine,
        "translation-move-0",
        "translation-delete-line",
        "translation-deletes-the-selected-line-the-9eb70e2e",
    ),
];

fn lead_in_bold(text: &str) -> gpui::Div {
    let row = div().flex().flex_row().flex_wrap();
    match text.split_once(':') {
        Some((head, rest)) => row
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(head.to_owned()),
            )
            .child(div().child(format!(":{rest}"))),
        None => row.child(text.to_owned()),
    }
}

impl Render for TranslationMatchingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let i18n = self.i18n.read(cx);
        let text = |key: &str| i18n.get(key).into_owned();
        let muted = colour_to_rgba(roles.muted());

        let help = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(lead_in_bold(&text("translation-original-the-text")))
            .child(lead_in_bold(&text("translation-translation-the-text")));

        let heading = |key: &str| {
            div()
                .flex_1()
                .min_w_0()
                .text_color(muted)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(text(key))
        };
        let mut grid = div().flex().flex_col().gap(px(12.0)).child(
            div()
                .flex()
                .flex_row()
                .gap(px(20.0))
                .child(heading("translation-original"))
                .child(heading("translation-translation")),
        );
        for pair in MOVES.chunks(2) {
            let mut row = div().flex().flex_row().gap(px(20.0));
            for &(mv, id, label, hint) in pair {
                let button = div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(MOVE_BUTTON_MIN_WIDTH_PX))
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(12.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.control()))
                    .cursor_pointer()
                    .hover(move |s| s.bg(colour_to_rgba(roles.hover())))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _: &MouseDownEvent, _, cx| {
                            shift_translation(mv, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(text(label));
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(4.0))
                        .child(button)
                        .child(div().text_color(muted).child(text(hint))),
                );
            }
            grid = grid.child(row);
        }

        let close = div()
            .id("translation-shift-close")
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(80.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(16.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.accent()))
            .text_color(colour_to_rgba(roles.on_accent()))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _: &MouseDownEvent, window, _| window.remove_window()),
            )
            .child(text("translation-close"));

        div()
            .id("translation-shift")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, _| {
                if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                    window.remove_window();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .p(px(24.0))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .child(help)
            .child(grid)
            .child(div().flex_1())
            .child(div().flex().flex_row().justify_end().child(close))
    }
}
