use std::rc::Rc;

use gpui::{App, BorrowAppContext as _, Entity, Window};
use hikari_editor_core::SplitTimeMode;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, EDITOR_AI_MENU,
    EditboxSelection, EditboxSelectionSource, EditedCaretSource, HotkeyWindow, LineSelectionPort,
    MediaSessionHandle, SettingsHandle,
};
use serde_json::{Value, json};

use crate::panel::EditorPanel;

fn shown_frame_ms(cx: &App) -> Option<i64> {
    let timeline = cx.try_global::<MediaSessionHandle>()?.0.read(cx).timeline();
    timeline.ms_at_frame(timeline.current_frame()?)
}

fn register_panel_action(
    reg: &mut CommandRegistry,
    panel: &Entity<EditorPanel>,
    id: &'static str,
    f: impl Fn(&mut EditorPanel, Option<&mut Window>, &mut gpui::Context<EditorPanel>) -> Value
    + Send
    + Sync
    + 'static,
) {
    let target = panel.clone();
    reg.register_handler(id, move |_args, window, cx| {
        Ok(target.update(cx, |p, cx| f(p, window, cx)))
    });
    let target_avail = panel.clone();
    reg.set_availability(id, move |cx| {
        if target_avail.read(cx).state().has_line() {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
}

/// Registers global and panel-bound edit-box commands in [`CommandRegistry`].
pub fn register_editor_commands(panel: Entity<EditorPanel>, cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }

    let source = panel.downgrade();
    cx.set_global(EditboxSelectionSource(Rc::new(move |cx: &App| {
        let panel = source.upgrade()?;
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

    let caret_panel = panel.downgrade();
    cx.set_global(EditedCaretSource(Rc::new(
        move |window: &Window, cx: &App| caret_panel.upgrade()?.read(cx).edited_caret(window, cx),
    )));

    let (read_panel, select_panel) = (panel.downgrade(), panel.downgrade());
    cx.set_global(LineSelectionPort {
        read: Rc::new(move |window, text, cx| {
            let panel = read_panel.upgrade()?;
            let panel = panel.read(cx);
            (panel.settings_window() == window).then(|| panel.line_selection(text, cx))?
        }),
        select: Rc::new(move |window, text, span, cx| {
            if let Some(panel) = select_panel
                .upgrade()
                .filter(|panel| panel.read(cx).settings_window() == window)
            {
                panel.update(cx, |panel, cx| panel.select_in_line(text, span, cx));
            }
        }),
    });

    cx.update_global::<CommandRegistry, _>(|reg, _cx| {
        let hide_panel = panel.clone();
        reg.register_handler("GLOBAL_EDITOR_HIDE_TAGS", move |_args, _window, cx| {
            let hidden = hide_panel.update(cx, |p, cx| {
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
                .boolean(ids::EDITOR_HIDE_TAGS, WindowId(0))
        });

        register_panel_action(reg, &panel, "EDITBOX_START_DIFFERENCE", |p, w, cx| {
            json!(p.insert_time_difference(false, w, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_END_DIFFERENCE", |p, w, cx| {
            json!(p.insert_time_difference(true, w, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_INSERT_BOLD", |p, w, cx| {
            json!(p.toggle_format_tag('b', w.as_deref(), cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_INSERT_ITALIC", |p, w, cx| {
            json!(p.toggle_format_tag('i', w.as_deref(), cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_UNDERLINE", |p, w, cx| {
            json!(p.toggle_format_tag('u', w.as_deref(), cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_STRIKEOUT", |p, w, cx| {
            json!(p.toggle_format_tag('s', w.as_deref(), cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_COLOR_PRIMARY", |p, _, cx| {
            json!(p.open_colour_dialog(1, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_COLOR_SECONDARY", |p, _, cx| {
            json!(p.open_colour_dialog(2, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_COLOR_OUTLINE", |p, _, cx| {
            json!(p.open_colour_dialog(3, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_CHANGE_COLOR_SHADOW", |p, _, cx| {
            json!(p.open_colour_dialog(4, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_COMMIT", |p, _, cx| {
            json!(p.commit(false, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_COMMIT_GO_NEXT_LINE", |p, _, cx| {
            json!(p.commit(true, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_REVERT_LINE", |p, _, cx| {
            json!(p.revert_line(cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_SET_DOUBTFUL", |p, _, cx| {
            json!(p.toggle_unconfirmed(cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_SHOW_AS_IT_WAS", |p, _, cx| {
            let next = !p.state().show_as_it_was();
            p.set_show_as_it_was(next, cx);
            json!(next)
        });
        register_panel_action(reg, &panel, "EDITBOX_HIDE_ORIGINAL", |p, _, cx| {
            json!(p.comment_out_original(cx))
        });
        register_panel_action(
            reg,
            &panel,
            "EDITBOX_PASTE_ALL_TO_TRANSLATION",
            |p, _, cx| json!(p.paste_all_to_translation(cx)),
        );
        register_panel_action(reg, &panel, "EDITBOX_TRIGGER_COMPLETION", |p, w, cx| {
            if let Some(window) = w {
                p.trigger_completion(window, cx);
                json!(true)
            } else {
                json!(false)
            }
        });

        let tag_button_ids: [&'static str; 20] = [
            "EDITBOX_TAG_BUTTON1",
            "EDITBOX_TAG_BUTTON2",
            "EDITBOX_TAG_BUTTON3",
            "EDITBOX_TAG_BUTTON4",
            "EDITBOX_TAG_BUTTON5",
            "EDITBOX_TAG_BUTTON6",
            "EDITBOX_TAG_BUTTON7",
            "EDITBOX_TAG_BUTTON8",
            "EDITBOX_TAG_BUTTON9",
            "EDITBOX_TAG_BUTTON10",
            "EDITBOX_TAG_BUTTON11",
            "EDITBOX_TAG_BUTTON12",
            "EDITBOX_TAG_BUTTON13",
            "EDITBOX_TAG_BUTTON14",
            "EDITBOX_TAG_BUTTON15",
            "EDITBOX_TAG_BUTTON16",
            "EDITBOX_TAG_BUTTON17",
            "EDITBOX_TAG_BUTTON18",
            "EDITBOX_TAG_BUTTON19",
            "EDITBOX_TAG_BUTTON20",
        ];
        for (idx, cmd_id) in tag_button_ids.into_iter().enumerate() {
            register_panel_action(reg, &panel, cmd_id, move |p, w, cx| {
                json!(p.trigger_tag_button(idx, w.as_deref(), cx))
            });
        }

        let place_run_ids: [&'static str; 9] = [
            "EDITBOX_PLACE_RUN_1",
            "EDITBOX_PLACE_RUN_2",
            "EDITBOX_PLACE_RUN_3",
            "EDITBOX_PLACE_RUN_4",
            "EDITBOX_PLACE_RUN_5",
            "EDITBOX_PLACE_RUN_6",
            "EDITBOX_PLACE_RUN_7",
            "EDITBOX_PLACE_RUN_8",
            "EDITBOX_PLACE_RUN_9",
        ];
        for (idx, cmd_id) in place_run_ids.into_iter().enumerate() {
            register_panel_action(reg, &panel, cmd_id, move |p, w, cx| {
                json!(p.place_run_in_translation(idx, w.as_deref(), cx))
            });
        }

        register_panel_action(reg, &panel, "GLOBAL_NEXT_LINE", |p, _, cx| {
            json!(p.next_line(true, cx))
        });
        register_panel_action(reg, &panel, "GLOBAL_PREVIOUS_LINE", |p, _, cx| {
            json!(p.next_line(false, cx))
        });
        register_panel_action(reg, &panel, "GLOBAL_INSERT_HARD_SPACE", |p, w, cx| {
            json!(p.insert_hard_space(w, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_SPLIT_LINE", |p, w, cx| {
            json!(p.split_line(w.as_deref(), cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_FIND_NEXT_DOUBTFUL", |p, _, cx| {
            json!(p.find_next_unconfirmed(cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_FIND_NEXT_UNTRANSLATED", |p, _, cx| {
            json!(p.find_next_untranslated(cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_INSERT_AS_IT_WAS", |p, w, cx| {
            let role = p.active_role();
            json!(p.insert_as_it_was(role, w.as_deref(), cx))
        });
        register_panel_action(
            reg,
            &panel,
            "EDITBOX_PASTE_SELECTION_TO_TRANSLATION",
            |p, w, cx| json!(p.paste_selection_to_translation(w.as_deref(), cx)),
        );
        register_panel_action(
            reg,
            &panel,
            "EDITBOX_SPLIT_AT_CURSOR_ESTIMATE",
            |p, _, cx| {
                let role = p.active_role();
                json!(p.split_line_here(role, SplitTimeMode::Estimate, cx))
            },
        );
        register_panel_action(reg, &panel, "EDITBOX_SPLIT_AT_CURSOR_KEEP", |p, _, cx| {
            let role = p.active_role();
            json!(p.split_line_here(role, SplitTimeMode::Keep, cx))
        });
        register_panel_action(reg, &panel, "EDITBOX_SPLIT_AT_CURSOR_VIDEO", |p, _, cx| {
            let Some(ms) = shown_frame_ms(cx) else {
                return json!(false);
            };
            let role = p.active_role();
            json!(p.split_line_here(role, SplitTimeMode::AtVideoMs(ms), cx))
        });

        let ai_menu = panel.clone();
        reg.register(CommandDescriptor::custom(
            EDITOR_AI_MENU,
            HotkeyWindow::Editor,
        ));
        reg.register_handler(EDITOR_AI_MENU, move |_args, window, cx| {
            let opened = window.is_some_and(|window| {
                ai_menu.update(cx, |panel, cx| {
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
        let style_panel = panel.clone();
        reg.register_handler("EDITBOX_EDIT_STYLE", move |_args, window, cx| {
            let style = {
                let p = style_panel.read(cx);
                if !p.state().has_line() {
                    return Err(CommandError::Execution("no active line".to_owned()));
                }
                p.state().style().to_owned()
            };
            CommandRegistry::dispatch_global("style.edit", &json!({ "style": style }), window, cx)
        });
    });
}
