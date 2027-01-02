use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Entity, Focusable as _, Global, WeakEntity, Window};
use hikari_editor_core::{MAX_TAG_BUTTONS, SplitTimeMode};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, EDITOR_AI_MENU,
    EditboxSelection, EditboxSelectionSource, EditedCaretSource, HotkeyWindow, I18nHandle,
    LineSelectionPort, MediaSessionHandle, MenuItem, SettingsHandle, WorkspaceHandle,
    command_window, has_tag_button, register_panel_menu, shell_window_of,
};
use serde_json::{Value, json};

use crate::panel::{EDITOR_PANEL_NAME, EditorPanel};

const SHOW_FRAMES_COMMAND_ID: &str = "lineEditor.showFrames";

fn shown_frame_ms(cx: &App) -> Option<i64> {
    let timeline = cx.try_global::<MediaSessionHandle>()?.0.read(cx).timeline();
    timeline.ms_at_frame(timeline.current_frame()?)
}

#[derive(Default)]
struct EditorPanels(HashMap<WindowId, WeakEntity<EditorPanel>>);

impl Global for EditorPanels {}

fn panel_in(window: WindowId, cx: &App) -> Option<Entity<EditorPanel>> {
    cx.try_global::<EditorPanels>()?.0.get(&window)?.upgrade()
}

fn active_window(cx: &App) -> WindowId {
    cx.global::<WorkspaceHandle>().0.read(cx).active_window()
}

fn command_panel(
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Entity<EditorPanel>, CommandError> {
    command_window(window, cx)
        .and_then(|window| panel_in(window, cx))
        .ok_or_else(|| CommandError::Execution("this window has no line editor".to_owned()))
}

fn register_panel_action(
    reg: &mut CommandRegistry,
    id: &str,
    f: impl Fn(&mut EditorPanel, Option<&mut Window>, &mut gpui::Context<EditorPanel>) -> Value
    + Send
    + Sync
    + 'static,
) {
    reg.register_handler(id, move |_args, window, cx| {
        let panel = command_panel(window.as_deref(), cx)?;
        Ok(panel.update(cx, |p, cx| f(p, window, cx)))
    });
    reg.set_availability(id, line_availability);
}

fn line_availability(cx: &App) -> CommandAvailability {
    if panel_in(active_window(cx), cx).is_some_and(|panel| panel.read(cx).state().has_line()) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

fn register_panel_view_action(
    reg: &mut CommandRegistry,
    id: &'static str,
    f: impl Fn(&mut EditorPanel, Option<&mut Window>, &mut gpui::Context<EditorPanel>) -> Value
    + Send
    + Sync
    + 'static,
) {
    reg.register_handler(id, move |_args, window, cx| {
        let panel = command_panel(window.as_deref(), cx)?;
        Ok(panel.update(cx, |p, cx| f(p, window, cx)))
    });
    reg.set_availability(id, |cx| {
        if panel_in(active_window(cx), cx).is_some() {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
}

fn install_caret_sources(cx: &mut App) {
    cx.set_global(EditboxSelectionSource(Rc::new(|cx: &App| {
        let panel = panel_in(active_window(cx), cx)?;
        let panel = panel.read(cx);
        if !panel.state().has_line() {
            return None;
        }
        let (start_utf16, end_utf16) = panel.edited_selection_utf16(cx);
        Some(EditboxSelection {
            start_utf16,
            end_utf16,
            tags_hidden: !panel.show_tags(),
        })
    })));
    cx.set_global(EditedCaretSource(Rc::new(|window: &Window, cx: &App| {
        let shell = shell_window_of(window.window_handle().window_id(), cx)?;
        panel_in(shell, cx)?.read(cx).edited_caret(window, cx)
    })));
    cx.set_global(LineSelectionPort {
        read: Rc::new(|window, text, cx| panel_in(window, cx)?.read(cx).line_selection(text, cx)),
        select: Rc::new(|window, text, span, cx| {
            if let Some(panel) = panel_in(window, cx) {
                panel.update(cx, |panel, cx| panel.select_in_line(text, span, cx));
            }
        }),
    });
}

fn time_form_rows(cx: &mut App) -> Vec<MenuItem> {
    let Some(panel) = panel_in(active_window(cx), cx) else {
        return Vec::new();
    };
    let state = panel.read(cx).state();
    let (shown, available) = (state.show_frames(), state.frames_available());
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    [("editor-show-times", false), ("editor-show-frames", true)]
        .map(|(label, frames)| {
            MenuItem::literal(SHOW_FRAMES_COMMAND_ID, i18n.get(label).into_owned())
                .args(json!(frames))
                .radio(shown == frames)
                .enabled(available)
                .into()
        })
        .into()
}

/// Makes `panel` its shell window's line editor and registers the edit-box commands, which act on
/// the line editor of the window they come from.
pub fn register_editor_commands(panel: Entity<EditorPanel>, cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let shell = panel.read(cx).settings_window();
    cx.default_global::<EditorPanels>()
        .0
        .insert(shell, panel.downgrade());
    install_caret_sources(cx);
    register_panel_menu(cx, EDITOR_PANEL_NAME, time_form_rows);

    cx.update_global::<CommandRegistry, _>(|reg, _cx| {
        reg.register_handler(SHOW_FRAMES_COMMAND_ID, |frames, window, cx| {
            let frames = frames.as_bool().unwrap_or_default();
            command_panel(window.as_deref(), cx)?
                .update(cx, |panel, cx| panel.set_show_frames(frames, cx));
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_EDITOR_HIDE_TAGS", |_args, window, cx| {
            let hidden = command_panel(window.as_deref(), cx)?.update(cx, |p, cx| {
                p.toggle_show_tags(cx);
                !p.show_tags()
            });
            Ok(json!({ "hidden": hidden }))
        });
        reg.set_checked("GLOBAL_EDITOR_HIDE_TAGS", |cx| {
            if !cx.has_global::<SettingsHandle>() {
                return false;
            }
            cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .boolean(ids::EDITOR_HIDE_TAGS, active_window(cx))
        });

        register_panel_action(reg, "EDITBOX_START_DIFFERENCE", |p, w, cx| {
            json!(p.insert_time_difference(false, w, cx))
        });
        register_panel_action(reg, "EDITBOX_END_DIFFERENCE", |p, w, cx| {
            json!(p.insert_time_difference(true, w, cx))
        });
        register_panel_action(reg, "EDITBOX_INSERT_BOLD", |p, w, cx| {
            json!(p.toggle_format_tag('b', w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_INSERT_ITALIC", |p, w, cx| {
            json!(p.toggle_format_tag('i', w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_UNDERLINE", |p, w, cx| {
            json!(p.toggle_format_tag('u', w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_STRIKEOUT", |p, w, cx| {
            json!(p.toggle_format_tag('s', w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_COLOR_PRIMARY", |p, _, cx| {
            json!(p.open_colour_dialog(1, cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_COLOR_SECONDARY", |p, _, cx| {
            json!(p.open_colour_dialog(2, cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_COLOR_OUTLINE", |p, _, cx| {
            json!(p.open_colour_dialog(3, cx))
        });
        register_panel_action(reg, "EDITBOX_CHANGE_COLOR_SHADOW", |p, _, cx| {
            json!(p.open_colour_dialog(4, cx))
        });
        register_panel_action(reg, "EDITBOX_COMMIT", |p, _, cx| json!(p.commit(false, cx)));
        register_panel_action(reg, "EDITBOX_COMMIT_GO_NEXT_LINE", |p, _, cx| {
            json!(p.commit(true, cx))
        });
        register_panel_action(reg, "EDITBOX_REVERT_LINE", |p, _, cx| {
            json!(p.revert_line(cx))
        });
        register_panel_action(reg, "EDITBOX_SET_DOUBTFUL", |p, _, cx| {
            json!(p.toggle_unconfirmed(cx))
        });
        register_panel_action(reg, "EDITBOX_SHOW_AS_IT_WAS", |p, _, cx| {
            let next = !p.state().show_as_it_was();
            p.set_show_as_it_was(next, cx);
            json!(next)
        });
        register_panel_action(reg, "EDITBOX_HIDE_ORIGINAL", |p, _, cx| {
            json!(p.comment_out_original(cx))
        });
        register_panel_action(reg, "EDITBOX_PASTE_ALL_TO_TRANSLATION", |p, _, cx| {
            json!(p.paste_all_to_translation(cx))
        });
        register_panel_action(reg, "EDITBOX_TRIGGER_COMPLETION", |p, _, cx| {
            p.trigger_completion(cx);
            json!(true)
        });
        register_panel_view_action(reg, "EDITBOX_TEXT_SIZE_INCREASE", |p, _, cx| {
            json!(p.step_text_size(1, cx))
        });
        register_panel_view_action(reg, "EDITBOX_TEXT_SIZE_DECREASE", |p, _, cx| {
            json!(p.step_text_size(-1, cx))
        });
        register_panel_view_action(reg, "EDITBOX_TEXT_SIZE_RESET", |p, _, cx| {
            json!(p.reset_text_size(cx))
        });

        for idx in 0..MAX_TAG_BUTTONS {
            let id = format!("EDITBOX_TAG_BUTTON{}", idx + 1);
            register_panel_action(reg, &id, move |p, w, cx| {
                json!(p.trigger_tag_button(idx, w.as_deref(), cx))
            });
            reg.set_availability(&id, move |cx| {
                if has_tag_button(idx, cx) {
                    line_availability(cx)
                } else {
                    CommandAvailability::Hidden
                }
            });
        }

        register_panel_action(reg, "EDITBOX_PLACE_NEXT_RUN", |p, w, cx| {
            json!(p.place_run_in_translation(0, w.as_deref(), cx))
        });
        for run in 1..=9 {
            let id = format!("EDITBOX_PLACE_RUN_{run}");
            register_panel_action(reg, &id, move |p, w, cx| {
                json!(p.place_run_in_translation(run, w.as_deref(), cx))
            });
        }

        register_panel_action(reg, "GLOBAL_NEXT_LINE", |p, _, cx| {
            json!(p.next_line(true, cx))
        });
        register_panel_action(reg, "GLOBAL_PREVIOUS_LINE", |p, _, cx| {
            json!(p.next_line(false, cx))
        });
        register_panel_action(reg, "GLOBAL_INSERT_HARD_SPACE", |p, w, cx| {
            json!(p.insert_hard_space(w, cx))
        });
        register_panel_action(reg, "EDITBOX_SPLIT_LINE", |p, w, cx| {
            json!(p.split_line(w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_FIND_NEXT_DOUBTFUL", |p, _, cx| {
            json!(p.find_next_unconfirmed(cx))
        });
        register_panel_action(reg, "EDITBOX_FIND_NEXT_UNTRANSLATED", |p, _, cx| {
            json!(p.find_next_untranslated(cx))
        });
        register_panel_action(reg, "EDITBOX_INSERT_AS_IT_WAS", |p, w, cx| {
            let role = p.active_role();
            json!(p.insert_as_it_was(role, w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_PASTE_SELECTION_TO_TRANSLATION", |p, w, cx| {
            json!(p.paste_selection_to_translation(w.as_deref(), cx))
        });
        register_panel_action(reg, "EDITBOX_SPLIT_AT_CURSOR_ESTIMATE", |p, _, cx| {
            let role = p.active_role();
            json!(p.split_line_here(role, SplitTimeMode::Estimate, cx))
        });
        register_panel_action(reg, "EDITBOX_SPLIT_AT_CURSOR_KEEP", |p, _, cx| {
            let role = p.active_role();
            json!(p.split_line_here(role, SplitTimeMode::Keep, cx))
        });
        register_panel_action(reg, "EDITBOX_SPLIT_AT_CURSOR_VIDEO", |p, _, cx| {
            let Some(ms) = shown_frame_ms(cx) else {
                return json!(false);
            };
            let role = p.active_role();
            json!(p.split_line_here(role, SplitTimeMode::AtVideoMs(ms), cx))
        });

        reg.register(CommandDescriptor::custom(
            EDITOR_AI_MENU,
            HotkeyWindow::Editor,
        ));
        reg.register_handler(EDITOR_AI_MENU, |_args, window, cx| {
            let panel = command_panel(window.as_deref(), cx)?;
            let opened = window.is_some_and(|window| {
                panel.update(cx, |panel, cx| {
                    let opens =
                        panel.has_ai_actions(cx) && panel.line_text_has_keyboard(window, cx);
                    if opens {
                        panel.open_ai_menu(window, cx);
                    }
                    opens
                })
            });
            Ok(json!(opened))
        });
        register_panel_action(reg, "EDITBOX_EDIT_STYLE", |p, w, cx| {
            let in_use = (w.as_deref()).is_some_and(|w| p.focus_handle(cx).contains_focused(w, cx));
            json!(if in_use {
                p.request_edit_style(w, cx)
            } else {
                p.open_style_manager(w, cx)
            })
        });
    });
}
