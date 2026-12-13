#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Entity, EntityInputHandler as _, TestAppContext,
    VisualTestContext,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::{
    EditorPanel, TagButtonSettingsList, bind_ass_input_keys, register_editor_commands,
    register_editor_panel, tag_button_accessible_name,
};
use hikari_editor_core::TagButtonType;
use hikari_i18n::Pseudo;
use hikari_seams::{EditorField, TextOffsetSpace};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    CommandRegistry, EditorFocusEntity, EditorFocusHandle, HotkeyWindow, I18nEntity, I18nHandle,
    InlineOverlayHandle, InlineOverlayHost, Keymap, MediaSessionEntity, MediaSessionHandle,
    SettingsEntity, SettingsHandle, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
    WorkspaceHandle, hotkey_id_of, hotkey_name, install_shell_globals,
};
use serde_json::json;

const TAGGED_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 480

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Hi{\\i0} there
Dialogue: 0,0:00:02.00,0:00:03.00,Sign,,0,0,0,,sign
";

fn install_editor_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);

    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut s = SharedSessionEntity::new();
        s.bind_workspace(&workspace, cx);
        s
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    let focus = cx.new(|_| EditorFocusEntity::new());
    cx.set_global(EditorFocusHandle(focus));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
}

fn open_sample_line(vcx: &mut VisualTestContext, row: usize) {
    vcx.update(|_window, cx| {
        let doc = SubtitleDocument::new(load_ass(TAGGED_ASS.as_bytes()).document);
        let line_id = doc.lines().nth(row).expect("sample row").id;
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let session = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("active session");
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(line_id), cx);
        });
    });
}

fn build_panel(cx: &mut TestAppContext) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(install_editor_globals);
    let (panel, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    vcx.update(|_window, cx| {
        register_editor_commands(panel.clone(), cx);
    });
    (panel, vcx)
}

// parity: LineEditorOptionsTest::framesSwitchLeftTheEditorAndPersists
#[gpui::test]
fn frames_switch_left_the_editor_and_persists(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    let reloaded = vcx.update(|window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        assert!(!panel.read(cx).show_frames());
        panel.update(cx, |p, cx| p.set_show_frames(true, cx));
        assert!(
            settings
                .read(cx)
                .boolean(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, WindowId(0))
        );
        let i18n = cx.global::<I18nHandle>().0.clone();
        cx.new(|cx| EditorPanel::new(i18n, window, cx))
    });

    vcx.update(|_window, cx| {
        assert!(reloaded.read(cx).show_frames());
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| {
            s.set(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, false, cx)
        });
    });

    vcx.update(|_window, cx| {
        assert!(!reloaded.read(cx).show_frames());
    });
}

// parity: LineEditorOptionsTest::tagsShownByDefaultAndTheChoicePersists
#[gpui::test]
fn tags_shown_by_default_and_the_choice_persists(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    let reloaded = vcx.update(|window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        assert!(panel.read(cx).show_tags());
        assert_eq!(panel.read(cx).state().text(), "{\\i1}Hi{\\i0} there");
        assert!(
            !cx.global::<CommandRegistry>()
                .is_checked("GLOBAL_EDITOR_HIDE_TAGS", cx)
        );

        CommandRegistry::dispatch_global("GLOBAL_EDITOR_HIDE_TAGS", &json!({}), Some(window), cx)
            .expect("toggle hide tags");
        assert!(!panel.read(cx).show_tags());
        assert_eq!(panel.read(cx).state().text(), "Hi there");
        assert!(
            cx.global::<CommandRegistry>()
                .is_checked("GLOBAL_EDITOR_HIDE_TAGS", cx)
        );
        assert!(
            settings
                .read(cx)
                .boolean(ids::EDITOR_HIDE_TAGS, WindowId(0))
        );
        assert_eq!(
            settings.read(cx).integer(ids::GRID_TAGS_MODE, WindowId(0)),
            0
        );

        let i18n = cx.global::<I18nHandle>().0.clone();
        cx.new(|cx| EditorPanel::new(i18n, window, cx))
    });

    vcx.update(|_window, cx| {
        assert!(!reloaded.read(cx).show_tags());
        assert_eq!(reloaded.read(cx).state().text(), "Hi there");
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_HIDE_TAGS, false, cx));
    });

    vcx.update(|_window, cx| {
        assert!(reloaded.read(cx).show_tags());
        assert_eq!(reloaded.read(cx).state().text(), "{\\i1}Hi{\\i0} there");
    });
}

// parity: LineEditorOptionsTest::hideTagsCommandIsBindable
#[gpui::test]
fn hide_tags_command_is_bindable(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    vcx.update(|window, cx| {
        let id = hotkey_id_of("GLOBAL_EDITOR_HIDE_TAGS").expect("builtin hotkey id");
        assert!(id > 0);
        assert_eq!(hotkey_name(id), Some("Hide tags in the line editor"));

        let mut keymap = Keymap::with_defaults();
        assert_eq!(
            keymap.shortcut_for("GLOBAL_EDITOR_HIDE_TAGS", Some(HotkeyWindow::Global)),
            None
        );
        keymap.set_binding(
            HotkeyWindow::Global,
            "GLOBAL_EDITOR_HIDE_TAGS",
            "Ctrl-Shift-Y",
        );
        assert_eq!(
            keymap.shortcut_for("GLOBAL_EDITOR_HIDE_TAGS", Some(HotkeyWindow::Global)),
            Some("Ctrl-Shift-Y")
        );

        CommandRegistry::dispatch_global("GLOBAL_EDITOR_HIDE_TAGS", &json!({}), Some(window), cx)
            .expect("dispatch hide tags");
        assert!(!panel.read(cx).show_tags());
        CommandRegistry::dispatch_global("GLOBAL_EDITOR_HIDE_TAGS", &json!({}), Some(window), cx)
            .expect("dispatch show tags");
        assert!(panel.read(cx).show_tags());
    });
}

// parity: LineEditorOptionsTest::tagButtonsFromThePopoverAndTheMenu
#[gpui::test]
fn tag_buttons_from_the_popover_and_the_menu(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    let popover = vcx.update(|_window, cx| {
        assert_eq!(panel.read(cx).tag_buttons().count(), 0);
        let popover = panel.read(cx).tag_button_popover().clone();
        panel.update(cx, |p, cx| p.open_add_tag_button_popover(cx));
        popover.update(cx, |pop, cx| {
            pop.set_name("Blur", cx);
            pop.set_tag("blur2", cx);
            assert!(pop.problem().is_some());
            assert!(!pop.can_save());
            assert!(!pop.try_save(cx));
            pop.set_tag("\\blur2", cx);
            assert!(pop.problem().is_none());
            assert_eq!(pop.preview_label(), "Blur");
            assert!(pop.try_save(cx));
        });
        popover
    });

    vcx.update(|_window, cx| {
        assert_eq!(panel.read(cx).tag_buttons().count(), 1);
        assert_eq!(
            panel.read(cx).tag_buttons().button(0).unwrap().tag,
            "\\blur2"
        );

        panel.update(cx, |p, cx| p.open_add_tag_button_popover(cx));
        popover.update(cx, |pop, cx| {
            pop.set_name("Bold", cx);
            pop.set_tag("\\b1", cx);
            pop.set_icon("tag-bold", cx);
            assert!(pop.try_save(cx));
        });
    });

    vcx.update(|_window, cx| {
        assert_eq!(panel.read(cx).tag_buttons().count(), 2);
        assert_eq!(
            panel.read(cx).tag_buttons().button(1).unwrap().icon,
            "tag-bold"
        );
        assert_eq!(
            panel.read(cx).can_move_tag_button_visual(1, cx),
            (true, false)
        );
        panel.update(cx, |p, cx| {
            assert_eq!(p.move_tag_button_visual(1, false, cx), Some(0));
        });
        assert_eq!(panel.read(cx).tag_buttons().button(0).unwrap().name, "Bold");
        assert_eq!(panel.read(cx).tag_buttons().button(1).unwrap().name, "Blur");

        panel.update(cx, |p, cx| p.open_edit_tag_button_popover(1, cx));
        popover.update(cx, |pop, cx| {
            assert_eq!(pop.name(), "Blur");
            assert_eq!(pop.tag(), "\\blur2");
            pop.set_name("Soft", cx);
            pop.set_tag("\\blur4", cx);
            assert!(pop.try_save(cx));
        });
    });

    vcx.update(|window, cx| {
        assert_eq!(
            panel.read(cx).tag_buttons().button(1).unwrap().tag,
            "\\blur4"
        );

        let i18n = cx.global::<I18nHandle>().0.clone();
        let reloaded = cx.new(|cx| EditorPanel::new(i18n, window, cx));
        assert_eq!(reloaded.read(cx).tag_buttons().count(), 2);
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(0).unwrap().icon,
            "tag-bold"
        );
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(1).unwrap().name,
            "Soft"
        );

        reloaded.update(cx, |p, cx| {
            assert!(p.remove_tag_button(0, cx));
            assert!(p.trigger_tag_button(0, Some(window), cx));
        });
        assert!(reloaded.read(cx).state().text().contains("\\blur4"));

        reloaded.update(cx, |p, cx| {
            assert!(
                p.add_tag_button(
                    String::new(),
                    "\\i1".to_owned(),
                    TagButtonType::AtCaret,
                    "tag-italic".to_owned(),
                    cx,
                )
                .is_ok()
            );
        });
        let icon_only = reloaded.read(cx).tag_buttons().button(1).unwrap();
        assert_eq!(tag_button_accessible_name(icon_only), "\\i1");
    });
}

// parity: LineEditorOptionsTest::tagButtonMovesFollowTheLayoutDirection
#[gpui::test]
fn tag_button_moves_follow_the_layout_direction(cx: &mut TestAppContext) {
    for right_to_left in [false, true] {
        let (panel, vcx) = build_panel(cx);
        open_sample_line(vcx, 0);
        vcx.update(|_window, cx| {
            let i18n = cx.global::<I18nHandle>().0.clone();
            if right_to_left {
                i18n.update(cx, |i, cx| i.set_pseudo(Pseudo::RightToLeft, cx));
            }
            assert_eq!(i18n.read(cx).right_to_left(), right_to_left);

            panel.update(cx, |p, cx| {
                assert!(
                    p.add_tag_button(
                        "A".into(),
                        "\\b1".into(),
                        TagButtonType::AtCaret,
                        String::new(),
                        cx
                    )
                    .is_ok()
                );
                assert!(
                    p.add_tag_button(
                        "B".into(),
                        "\\i1".into(),
                        TagButtonType::AtCaret,
                        String::new(),
                        cx
                    )
                    .is_ok()
                );
                assert!(
                    p.add_tag_button(
                        "C".into(),
                        "\\u1".into(),
                        TagButtonType::AtCaret,
                        String::new(),
                        cx
                    )
                    .is_ok()
                );
            });

            let visual_names = |panel: &Entity<EditorPanel>, cx: &App| -> String {
                panel
                    .read(cx)
                    .visual_tag_button_order(cx)
                    .into_iter()
                    .map(|idx| {
                        panel
                            .read(cx)
                            .tag_buttons()
                            .button(idx)
                            .unwrap()
                            .name
                            .as_str()
                    })
                    .collect()
            };
            assert_eq!(
                visual_names(&panel, cx),
                if right_to_left { "CBA" } else { "ABC" }
            );

            panel.update(cx, |p, cx| {
                let target = p.move_tag_button_visual(1, false, cx);
                assert_eq!(target, Some(if right_to_left { 2 } else { 0 }));
            });
            assert_eq!(
                visual_names(&panel, cx),
                if right_to_left { "BCA" } else { "BAC" }
            );

            let b_idx = if right_to_left { 2 } else { 0 };
            assert_eq!(
                panel.read(cx).can_move_tag_button_visual(b_idx, cx),
                (false, true)
            );
            panel.update(cx, |p, cx| {
                assert_eq!(p.move_tag_button_visual(b_idx, true, cx), Some(1));
            });
            assert_eq!(
                visual_names(&panel, cx),
                if right_to_left { "CBA" } else { "ABC" }
            );

            let edge_idx = if right_to_left { 0 } else { 2 };
            assert_eq!(
                panel.read(cx).can_move_tag_button_visual(edge_idx, cx),
                (true, false)
            );
        });
    }
}

// parity: LineEditorOptionsTest::tagButtonsListInSettings
#[gpui::test]
fn tag_buttons_list_in_settings(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let list = vcx.update(|_window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let i18n = cx.global::<I18nHandle>().0.clone();
        panel.update(cx, |p, cx| {
            assert!(
                p.add_tag_button(
                    "One".into(),
                    "\\b1".into(),
                    TagButtonType::AtCaret,
                    String::new(),
                    cx
                )
                .is_ok()
            );
            assert!(
                p.add_tag_button(
                    "Two".into(),
                    "\\i1".into(),
                    TagButtonType::AtCaret,
                    "tag-italic".into(),
                    cx
                )
                .is_ok()
            );
        });

        let list = cx
            .new(|cx| TagButtonSettingsList::new(settings.clone(), i18n.clone(), WindowId(0), cx));
        assert_eq!(list.read(cx).count(), 2);

        list.update(cx, |l, cx| {
            l.set_current_index(Some(1), cx);
            assert!(l.move_up(cx));
            assert_eq!(l.current_index(), Some(0));
            l.set_current_index(Some(1), cx);
            assert!(l.remove_current(cx));
            assert_eq!(l.count(), 1);
            l.open_add(cx);
        });
        let popover = list.read(cx).popover().clone();
        popover.update(cx, |pop, cx| {
            pop.set_name("Three", cx);
            pop.set_tag("\\u1", cx);
            pop.set_icon("tag-underline", cx);
            assert!(pop.try_save(cx));
        });
        list
    });

    vcx.update(|window, cx| {
        assert_eq!(list.read(cx).count(), 2);
        let i18n = cx.global::<I18nHandle>().0.clone();
        let reloaded = cx.new(|cx| EditorPanel::new(i18n, window, cx));
        assert_eq!(reloaded.read(cx).tag_buttons().count(), 2);
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(0).unwrap().name,
            "Two"
        );
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(0).unwrap().icon,
            "tag-italic"
        );
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(1).unwrap().name,
            "Three"
        );
        assert_eq!(
            reloaded.read(cx).tag_buttons().button(1).unwrap().tag,
            "\\u1"
        );
    });
}

// parity: LineEditorOptionsTest::editStyleOpensTheLinesStyle
#[gpui::test]
fn edit_style_opens_the_lines_style(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 1);

    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).state().style(), "Sign");

        let requested: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let requested_cb = Arc::clone(&requested);
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler("style.edit", move |args, _window, _cx| {
                let style = args
                    .get("style")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                requested_cb.lock().unwrap().push(style);
                Ok(json!(true))
            });
        });

        assert!(panel.update(cx, |p, cx| p.request_edit_style(Some(window), cx)));
        assert_eq!(requested.lock().unwrap().as_slice(), &["Sign"]);
    });
}

#[gpui::test]
fn ime_composition_and_focus_jump_work_on_ass_text_input(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    let input = vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |inp, cx| {
            inp.focus(window, cx);
            inp.select_utf8(0..0, Some(window), cx);
            inp.replace_and_mark_text_in_range(None, "にほん", Some(0..3), window, cx);
            assert_eq!(inp.marked_text(), Some("にほん"));
            assert_eq!(inp.marked_text_range(window, cx), Some(0..3));
            inp.replace_text_in_range(None, "日本", window, cx);
            assert_eq!(inp.marked_text(), None);
        });
        input
    });

    vcx.update(|_window, cx| {
        assert!(panel.read(cx).state().text().starts_with("日本"));
        let focus = cx.global::<EditorFocusHandle>().0.clone();
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let second_id = workspace
            .read(cx)
            .active_session(cx)
            .unwrap()
            .document()
            .lines()
            .nth(1)
            .unwrap()
            .id;
        focus.update(cx, |f, cx| {
            f.request(
                Some(second_id),
                EditorField::Text,
                Some(0..4),
                TextOffsetSpace::RawUtf8,
                false,
                true,
                cx,
            );
        });
    });

    vcx.update(|_window, cx| {
        assert_eq!(panel.read(cx).state().text(), "sign");
        assert_eq!(input.read(cx).selected_range_utf8(), 0..4);
    });
}

#[gpui::test]
fn draft_flush_hook_commits_pending_draft_before_undo(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    vcx.update(|window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::VIDEO_DISABLE_LIVE_EDITING, true, cx));
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |inp, cx| {
            inp.select_utf8(0..0, Some(window), cx);
            inp.replace_text_in_range(None, "!", window, cx);
        });
    });

    vcx.update(|_window, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().unwrap();
        assert!(session.read(cx).draft_line().is_some());
        session.update(cx, |doc, cx| {
            assert!(doc.undo(cx));
        });
    });

    vcx.update(|_window, cx| {
        assert_eq!(panel.read(cx).state().text(), "{\\i1}Hi{\\i0} there");
    });
}

#[gpui::test]
fn typing_a_word_stays_live_in_draft_and_undoes_as_one_step(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.run_until_parked();

    let (rev_before, hist_before) = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .unwrap();
        let s = session.read(cx);
        (s.session().revision(), s.session().history_size())
    });

    for ch in ["!", "?", "."] {
        vcx.update(|window, cx| {
            let input = panel.read(cx).original_input().clone();
            let end = input.read(cx).content().len();
            input.update(cx, |inp, cx| {
                inp.select_utf8(end..end, Some(window), cx);
                inp.replace_text_in_range(None, ch, window, cx);
            });
        });
        vcx.run_until_parked();
    }

    let (rev_during, draft_during) = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .unwrap();
        let s = session.read(cx);
        (
            s.session().revision(),
            s.session()
                .draft_text()
                .map(|b| String::from_utf8_lossy(b).into_owned()),
        )
    });
    assert_eq!(rev_during, rev_before);
    assert_eq!(draft_during.as_deref(), Some("{\\i1}Hi{\\i0} there!?."));

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            assert!(p.commit(false, cx));
        });
    });
    vcx.run_until_parked();

    let hist_after_commit = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .unwrap();
        let hist = session.read(cx).session().history_size();
        session.update(cx, |doc, cx| {
            assert!(doc.undo(cx));
        });
        hist
    });
    vcx.run_until_parked();
    let text_after_undo = vcx.update(|_, cx| panel.read(cx).state().text().to_owned());
    assert_eq!(hist_after_commit, hist_before + 1);
    assert_eq!(text_after_undo, "{\\i1}Hi{\\i0} there");
}
