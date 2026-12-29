#![forbid(unsafe_code)]

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, EntityInputHandler as _, FocusHandle,
    Focusable as _, InteractiveElement as _, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    ParentElement as _, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext,
    VisualTestContext, Window, div, point, px,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::ass_input::AssInputKind;
use hikari_editor::{
    AssTextInput, EditorFocusField, EditorPanel, RememberedRemoveTagsOptions, RemoveTagsLines,
    WritesWhileTyping, bind_ass_input_keys, register_editor_commands, register_editor_panel,
};
use hikari_editor_core::{
    BlockScope, CleanupOptions, CycleTagKind, EditorTextRole, TagCleanupOptions, TagFamilies,
    TagFamily, TimeFieldRole,
};
use hikari_grammar::checked_text;
use hikari_seams::{
    EditorField, ProblemMarker, ProblemSeverity, TextOffsetSpace, Timecodes, VideoMetadata,
};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::keymap_data::HotkeyAnswer;
use hikari_shell::{
    CommandRegistry, ContextMenuHost, EditorFocusEntity, EditorFocusHandle, GrammarMark,
    HotkeyWindow, I18nEntity, I18nHandle, InlineOverlayHandle, InlineOverlayHost, Keymap,
    KeymapHandle, LineSpan, LineText, MediaSessionEntity, MediaSessionHandle, ProblemsEntity,
    ProblemsHandle, SettingsEntity, SettingsHandle, SharedSessionEntity, SharedSessionHandle,
    WindowGrammar, WorkspaceEntity, WorkspaceHandle, edited_caret, install_shell_globals,
    line_selection, register_shell_window, select_in_line,
};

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
    open_line(vcx, TAGGED_ASS, row);
}

fn open_line(vcx: &mut VisualTestContext, script: &str, row: usize) {
    vcx.update(|_window, cx| {
        let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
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
        register_shell_window(window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    vcx.update(|_window, cx| {
        register_editor_commands(panel.clone(), cx);
    });
    (panel, vcx)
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
fn a_field_ends_a_composition_whose_text_it_refuses(cx: &mut TestAppContext) {
    cx.update(install_editor_globals);
    let (input, vcx) = cx.add_window_view(|window, cx| {
        register_shell_window(window, cx);
        AssTextInput::new("Layer", "", cx).with_kind(AssInputKind::Line {
            accepts: |c| c.is_ascii_digit(),
            max_chars: 3,
        })
    });
    vcx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "1", window, cx);
            for (preedit, committed, expected) in [("か", "か", "1"), ("２３", "23", "123")] {
                input.replace_and_mark_text_in_range(None, preedit, None, window, cx);
                input.replace_text_in_range(None, committed, window, cx);
                assert_eq!(input.content(), expected);
                assert_eq!(input.marked_text(), None);
            }
            input.select_utf8(0..2, Some(window), cx);
            input.replace_and_mark_text_in_range(None, "か", None, window, cx);
            input.replace_text_in_range(None, "か", window, cx);
            assert_eq!(input.content(), "123");
        });
    });
}

#[gpui::test]
fn cut_takes_the_selected_digits_out_of_a_frame_number(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.update(|window, cx| {
        let media = cx.global::<MediaSessionHandle>().0.clone();
        media.update(cx, |media, cx| {
            let timecodes = Timecodes::Cfr {
                fps_num: 10,
                fps_den: 1,
                frame_count: 100,
            };
            media.set_video(None, VideoMetadata::default(), timecodes, Vec::new(), cx);
        });
        panel.update(cx, |panel, cx| {
            panel.set_show_frames(true, cx);
            panel.focus_field(EditorFocusField::Start, Some(window), cx);
        });
    });
    vcx.run_until_parked();
    let start = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let field = panel.read(cx).time_field(TimeFieldRole::Start);
            field.text.clone()
        })
    };
    assert_eq!(start(vcx), "10");

    vcx.simulate_keystrokes("home shift-right shift-delete");
    assert_eq!(start(vcx), "0");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("1"));
}

#[gpui::test]
fn undo_commits_the_pending_draft_first(cx: &mut TestAppContext) {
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

#[gpui::test]
fn translation_hide_original_and_glossary_apply_live_to_editor_and_workspace(
    cx: &mut TestAppContext,
) {
    let (panel, vcx) = build_panel(cx);

    let (initial_hide, initial_save, initial_glossary) = vcx.update(|_, cx| {
        let p = panel.read(cx);
        let save = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .save_options()
            .hide_original_on_video;
        (
            p.hide_original_on_video(),
            save,
            p.translation_glossary().to_owned(),
        )
    });
    assert!(!initial_hide);
    assert!(!initial_save);
    assert!(initial_glossary.is_empty());

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            s.set(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, true, cx)
                .expect("set translation.hideOriginalOnVideo");
            s.set(ids::TRANSLATION_GLOSSARY, "gloss/ep01", cx)
                .expect("set translation.glossary");
        });
    });
    vcx.run_until_parked();

    let (hide_after, save_after, glossary_after) = vcx.update(|_, cx| {
        let p = panel.read(cx);
        let save = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .save_options()
            .hide_original_on_video;
        (
            p.hide_original_on_video(),
            save,
            p.translation_glossary().to_owned(),
        )
    });
    assert!(hide_after);
    assert!(save_after);
    assert_eq!(glossary_after, "gloss/ep01");

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            s.reset(ids::TRANSLATION_HIDE_ORIGINAL_ON_VIDEO, cx);
            s.reset(ids::TRANSLATION_GLOSSARY, cx);
        });
    });
    vcx.run_until_parked();

    let (hide_reset, save_reset, glossary_reset) = vcx.update(|_, cx| {
        let p = panel.read(cx);
        let save = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .save_options()
            .hide_original_on_video;
        (
            p.hide_original_on_video(),
            save,
            p.translation_glossary().to_owned(),
        )
    });
    assert!(!hide_reset);
    assert!(!save_reset);
    assert!(glossary_reset.is_empty());
}

#[gpui::test]
fn b2_cycle_save_count_remove_options_and_languages_apply_live(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);

    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().options().save_after_character_count, 1);
        assert!(p.translation_source_language().is_empty());
        assert!(p.translation_target_language().is_empty());
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Blur),
            CycleTagKind::Blur.default_values().as_slice()
        );
    });

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            s.set(ids::EDITING_CYCLE_VALUES_ALPHA, "00, 80, FF", cx)
                .expect("alpha");
            s.set(ids::EDITING_CYCLE_VALUES_AN, "2, 5, 8", cx)
                .expect("an");
            s.set(ids::EDITING_CYCLE_VALUES_BLUR, "0.5, 2", cx)
                .expect("blur");
            s.set(ids::EDITING_CYCLE_VALUES_BORD, "0, 3", cx)
                .expect("bord");
            s.set(ids::EDITING_CYCLE_VALUES_FSP, "0, 4", cx)
                .expect("fsp");
            s.set(ids::EDITING_CYCLE_VALUES_SHAD, "0, 2", cx)
                .expect("shad");
            s.set(ids::EDITOR_SAVE_AFTER_CHARACTER_COUNT, 25i64, cx)
                .expect("saveAfterCharacterCount");
            s.set(ids::TRANSLATION_SOURCE_LANGUAGE, "ja", cx)
                .expect("sourceLanguage");
            s.set(ids::TRANSLATION_TARGET_LANGUAGE, "pl", cx)
                .expect("targetLanguage");
            s.set(
                ids::TAGS_REMOVE_OPTIONS,
                r#"{"families":[4,14],"cleanup":{"cleanTags":true},"lines":"file","scope":"start"}"#,
                cx,
            )
            .expect("removeOptions");
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Alpha),
            &[b"00".to_vec(), b"80".to_vec(), b"FF".to_vec()]
        );
        assert_eq!(
            p.cycle_values_for(CycleTagKind::An),
            &[b"2".to_vec(), b"5".to_vec(), b"8".to_vec()]
        );
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Blur),
            &[b"0.5".to_vec(), b"2".to_vec()]
        );
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Bord),
            &[b"0".to_vec(), b"3".to_vec()]
        );
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Fsp),
            &[b"0".to_vec(), b"4".to_vec()]
        );
        assert_eq!(
            p.cycle_values_for(CycleTagKind::Shad),
            &[b"0".to_vec(), b"2".to_vec()]
        );
        assert_eq!(p.state().options().save_after_character_count, 25);
        assert_eq!(p.translation_source_language(), "ja");
        assert_eq!(p.translation_target_language(), "pl");
        let rm = p.remove_tags_options();
        assert!(rm.options.families.contains(TagFamily::Blur));
        assert!(rm.options.families.contains(TagFamily::Clip));
        assert!(rm.options.cleanup.clean_tags);
        assert_eq!(rm.options.scope, BlockScope::Start);
        assert_eq!(rm.lines, RemoveTagsLines::File);
    });

    let mut next_families = TagFamilies::EMPTY;
    next_families.insert(TagFamily::Colour);
    let updated_remove = RememberedRemoveTagsOptions {
        options: TagCleanupOptions {
            families: next_families,
            scope: BlockScope::Inline,
            cleanup: CleanupOptions {
                remove_comments: true,
                ..CleanupOptions::default()
            },
        },
        lines: RemoveTagsLines::Selected,
    };
    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.save_remove_tags_options(updated_remove, cx)));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).remove_tags_options(), updated_remove);
        let raw = cx
            .global::<SettingsHandle>()
            .0
            .read(cx)
            .text(ids::TAGS_REMOVE_OPTIONS, hikari_settings::WindowId(0));
        assert!(raw.contains("\"scope\":\"inline\""));
    });
}

#[gpui::test]
fn edited_caret_maps_raw_problem_spans_onto_the_shown_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    assert!(vcx.update(|window, cx| edited_caret(window, cx).is_none()));
    open_sample_line(vcx, 0);
    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            if p.show_tags() {
                p.toggle_show_tags(cx);
            }
        });
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |inp, cx| {
            inp.focus(window, cx);
            inp.select_utf8(2..2, Some(window), cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let caret = edited_caret(window, cx).expect("a line is open");
        assert_eq!(caret.field, EditorField::Text);
        assert_eq!(caret.raw_text, "{\\i1}Hi{\\i0} there");
        assert_eq!(caret.offset_utf16, 2);
        assert_eq!(caret.shown_span(5..7), 0..2);
        assert_eq!(caret.window, window.window_handle());
        assert!(caret.bounds.is_some_and(|b| b.size.height > gpui::px(0.0)));
    });
}

#[gpui::test]
fn a_dragged_time_is_marked_until_it_is_applied(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.run_until_parked();
    let end = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let panel = panel.read(cx);
            let text = panel.time_field(TimeFieldRole::End).text.clone();
            (text, panel.field_pending(EditorFocusField::End))
        })
    };
    let (before, _) = end(vcx);

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.right_press_time_field(TimeFieldRole::End, before.len(), 0, 0, cx);
            assert!(p.right_move_time_field(TimeFieldRole::End, 20, 0, cx));
        });
    });
    vcx.run_until_parked();
    let (dragged, pending) = end(vcx);
    assert_ne!(dragged, before);
    assert!(pending);

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.right_release_time_field(TimeFieldRole::End, cx);
            p.blur_editor_fields(cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(end(vcx), (dragged, false));
}

#[gpui::test]
fn problems_mark_the_shown_text_until_it_changes(cx: &mut TestAppContext) {
    let problems = cx.new(|_| ProblemsEntity::new());
    cx.update(|cx| cx.set_global(ProblemsHandle(problems.clone())));
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.run_until_parked();
    let line = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity();
        let session = session.expect("active session");
        session
            .read(cx)
            .session()
            .selection()
            .active
            .expect("active line")
    });
    let problem = |source_name: Option<&str>| ProblemMarker {
        line,
        field: EditorField::Text,
        byte_range: Some(5..7),
        severity: ProblemSeverity::Warning,
        code: "".into(),
        message_ftl: "".into(),
        fallback_text: "Too short".to_owned(),
        source_name: source_name.map(str::to_owned),
        fixes: Vec::new(),
    };
    problems.update(vcx, |store, cx| {
        for store_source in ["problems", "api"] {
            store.replace_source(store_source, vec![problem(Some("Checker"))], 1, cx);
        }
        store.replace_source("grammar", vec![problem(None)], 1, cx);
    });
    let marks = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| panel.read(cx).problem_marks(EditorTextRole::Original, cx))
    };
    let marked = |vcx: &mut VisualTestContext| {
        let marks = marks(vcx);
        let ranges: Vec<_> = marks
            .iter()
            .map(|mark| (mark.range.start, mark.range.end))
            .collect();
        ranges
    };
    assert_eq!(marked(vcx), [(5, 7)]);
    assert_eq!(marks(vcx)[0].tip, "Too short · Checker");

    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));
    assert_eq!(marked(vcx), [(0, 2)]);

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |input, cx| {
            input.select_utf8(0..0, Some(window), cx);
            input.replace_text_in_range(None, "x", window, cx);
        });
    });
    vcx.run_until_parked();
    assert!(marked(vcx).is_empty());
}

struct WithMenus {
    menus: Entity<ContextMenuHost>,
    panel: Option<Entity<EditorPanel>>,
}

impl Render for WithMenus {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.panel.clone())
            .child(self.menus.clone())
    }
}

#[gpui::test]
fn enter_in_a_field_menu_stays_on_the_line(cx: &mut TestAppContext) {
    cx.update(install_editor_globals);
    let (root, vcx) = cx.add_window_view(|window, cx| {
        register_shell_window(window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        WithMenus {
            menus: cx.new(|_| ContextMenuHost::new(i18n, Keymap::with_defaults())),
            panel: None,
        }
    });
    vcx.run_until_parked();
    let panel = vcx.update(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let panel = cx.new(|cx| EditorPanel::new(i18n, window, cx));
        root.update(cx, |root, cx| {
            root.panel = Some(panel.clone());
            cx.notify();
        });
        cx.write_to_clipboard(ClipboardItem::new_string("Guard".to_owned()));
        panel
    });
    open_sample_line(vcx, 0);
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::Actor, Some(window), cx);
        });
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("menu");
    assert!(root.read_with(vcx, |root, cx| root.menus.read(cx).is_open()));
    vcx.simulate_keystrokes("down enter");
    vcx.update(|_, cx| {
        let state = panel.read(cx).state();
        assert_eq!(state.text(), "{\\i1}Hi{\\i0} there");
        assert_eq!(state.actor(), "Guard");
    });
}

#[gpui::test]
fn moved_shortcuts_apply_in_the_line_text(cx: &mut TestAppContext) {
    const ADD_LINE_WRAP: i32 = 3014;
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 1);
    let press = |keys: &str, vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            let input = panel.read(cx).original_input().clone();
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_utf16(2, 2, Some(window), cx);
            });
        });
        vcx.simulate_keystrokes(keys);
        vcx.update(|_, cx| panel.read(cx).state().text().to_owned())
    };
    assert_eq!(press("shift-enter", vcx), "si\\Ngn");
    assert_eq!(press("ctrl-z", vcx), "sign");

    vcx.update(|_, cx| {
        let keymap = cx.global::<KeymapHandle>().0.clone();
        keymap.update(cx, |keymap, cx| {
            let (window, answer) = (HotkeyWindow::Editor, HotkeyAnswer::SetAnyway);
            keymap.map_gesture(ADD_LINE_WRAP, "Ctrl-Home", window, answer, cx);
        });
    });
    assert_eq!(press("shift-enter", vcx), "sign");
    assert_eq!(press("ctrl-home", vcx), "si\\Ngn");
}

#[gpui::test]
fn controls_without_a_text_box_answer_their_keys(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    for (field, key) in [
        (EditorFocusField::StyleChoice, "down"),
        (EditorFocusField::Comment, "space"),
        (EditorFocusField::Comment, "enter"),
    ] {
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.focus_field(field, Some(window), cx));
        });
        vcx.simulate_keystrokes(key);
        let keystroke = Keystroke::parse(key).expect("key name");
        vcx.simulate_event(KeyUpEvent { keystroke });
    }
    vcx.update(|_, cx| {
        let state = panel.read(cx).state();
        assert_eq!(state.text(), "{\\i1}Hi{\\i0} there");
        assert_eq!(state.style(), "Sign");
        assert!(state.comment());
    });
}

struct BetweenTabStops {
    before: FocusHandle,
    editor: Entity<EditorPanel>,
    after: FocusHandle,
}

impl Render for BetweenTabStops {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(div().track_focus(&self.before))
            .child(self.editor.clone())
            .child(div().track_focus(&self.after))
    }
}

#[gpui::test]
fn tab_enters_and_leaves_the_editor_at_its_ends(cx: &mut TestAppContext) {
    cx.update(install_editor_globals);
    let (host, vcx) = cx.add_window_view(|window, cx| {
        register_shell_window(window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        BetweenTabStops {
            before: cx.focus_handle().tab_stop(true),
            editor: cx.new(|cx| EditorPanel::new(i18n, window, cx)),
            after: cx.focus_handle().tab_stop(true),
        }
    });
    vcx.update(|window, _| window.activate_window());
    open_sample_line(vcx, 0);
    let (before, editor, after) = host.read_with(vcx, |h, _| {
        (h.before.clone(), h.editor.clone(), h.after.clone())
    });
    let focused_field = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        editor.read_with(vcx, |editor, _| editor.focused_field())
    };

    vcx.update(|window, cx| {
        window.focus(&before, cx);
        window.focus_next(cx);
    });
    assert_eq!(focused_field(vcx), EditorFocusField::Alignment);
    vcx.simulate_keystrokes("shift-tab");
    assert!(vcx.update(|window, _| before.is_focused(window)));

    vcx.update(|window, cx| {
        window.focus(&after, cx);
        window.focus_prev(cx);
    });
    assert_eq!(focused_field(vcx), EditorFocusField::MarginVertical);
    vcx.simulate_keystrokes("tab");
    assert!(vcx.update(|window, _| after.is_focused(window)));
}

#[gpui::test]
fn time_difference_goes_to_the_translation_caret(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let script = TAGGED_ASS
        .replace("PlayResX", "TLMode: Yes\nTLMode Style: Sign\nPlayResX")
        .replace(
            "Default,,0,0,0,,{\\i1}Hi{\\i0} there",
            "Sign,,0,0,0,,Hi there",
        )
        .replace(
            "0:00:02.00,0:00:03.00,Sign,,0,0,0,,sign",
            "0:00:01.00,0:00:02.00,Default,,0,0,0,,a\u{1F600}b",
        );
    open_line(vcx, &script, 0);
    vcx.update(|window, cx| {
        let media = cx.global::<MediaSessionHandle>().0.clone();
        media.update(cx, |media, cx| {
            let timecodes = Timecodes::Cfr {
                fps_num: 10,
                fps_den: 1,
                frame_count: 100,
            };
            media.set_video(None, VideoMetadata::default(), timecodes, Vec::new(), cx);
            media.set_current_frame(Some(14), cx);
        });
        let (original, translation) = {
            let panel = panel.read(cx);
            assert!(panel.state().translation_mode());
            (
                panel.original_input().clone(),
                panel.translation_input().clone(),
            )
        };
        translation.update(cx, |input, cx| input.select_utf16(3, 4, Some(window), cx));
        original.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_utf16(2, 2, Some(window), cx);
        });
        panel.update(cx, |panel, cx| {
            assert!(panel.insert_time_difference(false, Some(window), cx));
        });
        assert_eq!(panel.read(cx).state().translation_text(), "a\u{1F600}400");
    });
}

#[gpui::test]
fn typing_in_the_karaoke_layout_is_written_as_one_step(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    vcx.update(|window, cx| {
        window.activate_window();
        cx.set_global(WritesWhileTyping(Box::new(|_| true)));
    });
    open_sample_line(vcx, 1);
    let session = vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_utf16(0, 0, Some(window), cx);
        });
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        workspace.active_session_entity().expect("active session")
    });
    let steps = session.read_with(vcx, |session, _| session.session().history_size());
    let written = |text: &str, vcx: &mut VisualTestContext| {
        session.read_with(vcx, |session, _| {
            let session = session.session();
            assert!(session.draft_line().is_none());
            assert_eq!(session.history_size(), steps + 1);
            let line = session.document().lines().nth(1).expect("typed line");
            assert_eq!(line.text, text.as_bytes());
        });
    };

    vcx.simulate_input("ab");
    assert!(session.read_with(vcx, |session, _| session.session().draft_line().is_some()));
    vcx.executor().advance_clock(Duration::from_millis(300));
    vcx.run_until_parked();
    written("absign", vcx);

    vcx.simulate_input("c");
    vcx.update(|window, cx| {
        panel.update(cx, |panel, cx| {
            panel.focus_field(EditorFocusField::Start, Some(window), cx);
        });
    });
    vcx.run_until_parked();
    written("abcsign", vcx);
}

#[gpui::test]
fn closing_the_last_document_empties_the_editor(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.update(|window, cx| {
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        workspace.update(cx, |ws, cx| {
            let document = ws.active_document().expect("open document");
            assert!(ws.close(document, cx));
        });
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |input, cx| input.focus(window, cx));
    });
    vcx.simulate_input("typed");
    vcx.update(|_, cx| {
        let panel = panel.read(cx);
        assert!(!panel.state().has_line());
        assert_eq!(panel.state().style(), "");
        assert_eq!(panel.original_input().read(cx).content(), "");
    });
}

#[gpui::test]
fn the_text_position_grid_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 1);
    for (keys, expected) in [
        ("shift-tab enter down left enter", "{\\an4}sign"),
        ("shift-tab space 9", "{\\an9}sign"),
        ("shift-tab enter numpad3", "{\\an3}sign"),
        ("shift-tab enter 7", "{\\an7}sign"),
        ("shift-tab enter right escape tab", "{\\an7}sign"),
    ] {
        vcx.update(|window, cx| {
            let input = panel.read(cx).original_input().clone();
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        vcx.simulate_keystrokes(keys);
        vcx.update(|window, cx| {
            let panel = panel.read(cx);
            assert_eq!(
                panel.state().text(),
                expected,
                "{keys}: {:?}",
                panel.focused_field()
            );
            let text_box = panel.original_input().focus_handle(cx);
            assert!(text_box.is_focused(window), "{keys}");
        });
    }
}

#[gpui::test]
fn line_selection_follows_edits_and_works_while_the_document_is_locked(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    assert!(vcx.update(|_, cx| line_selection(WindowId(0), LineText::Edited, cx).is_none()));
    open_sample_line(vcx, 0);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            if p.show_tags() {
                p.toggle_show_tags(cx);
            }
        });
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .expect("active session");
        session.update(cx, |s, cx| {
            let line = s.selection().active.expect("active line");
            assert!(s.edit_draft_text(line, b"{\\i1}{\\b1}Hi{\\i0} there".to_vec(), cx));
        });
        select_in_line(WindowId(0), LineText::OnVideo, LineSpan::Raw(10..12), cx);
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let selection = line_selection(WindowId(0), LineText::OnVideo, cx).expect("a line is open");
        assert_eq!(selection.shown_utf16, 0..2);
        assert_eq!(selection.raw_utf16, 10..12);
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .expect("active session");
        session.update(cx, |s, cx| {
            s.update_session(cx, |session| session.set_read_only(true));
        });
        select_in_line(WindowId(0), LineText::Edited, LineSpan::Shown(3..900), cx);
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let selection = line_selection(WindowId(0), LineText::Edited, cx).expect("a line is open");
        assert_eq!(selection.shown_utf16, 3..8);
        assert_eq!(selection.raw_utf16, 18..23);
    });
}

#[gpui::test]
fn commands_and_selections_stay_in_the_window_they_come_from(cx: &mut TestAppContext) {
    let (first, vcx) = build_panel(cx);
    open_sample_line(vcx, 1);
    vcx.run_until_parked();
    let second_window = vcx.add_window(|window, cx| {
        let shell = register_shell_window(window, cx);
        assert_eq!(shell, WindowId(1));
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    let second = second_window.root(vcx).expect("open");
    vcx.update(|_, cx| {
        register_editor_commands(second.clone(), cx);
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        workspace.update(cx, |ws, cx| ws.activate_window(WindowId(1), cx));
    });
    open_sample_line(vcx, 1);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        select_in_line(WindowId(0), LineText::Edited, LineSpan::Shown(1..1), cx);
        select_in_line(WindowId(1), LineText::Edited, LineSpan::Shown(0..4), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let shown = |window, cx: &App| {
            line_selection(WindowId(window), LineText::Edited, cx).map(|s| s.shown_utf16)
        };
        assert_eq!(shown(0, cx), Some(1..1));
        assert_eq!(shown(1, cx), Some(0..4));
    });

    vcx.update(|window, cx| {
        CommandRegistry::dispatch_global(
            "GLOBAL_INSERT_HARD_SPACE",
            &serde_json::Value::Null,
            Some(window),
            cx,
        )
        .expect("the first window has a line editor");
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(first.read(cx).state().text(), "s\\hign");
        assert_eq!(second.read(cx).state().text(), "sign");
    });
}

#[gpui::test]
fn a_grammar_suggestion_changes_only_its_words_when_tags_are_hidden(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    vcx.update(|_, cx| {
        cx.set_global(WindowGrammar::new(
            Rc::new(|_, raw, format, _| {
                let checked = checked_text(raw, format).text;
                let (Some(at), Some(start)) = (raw.find("there"), checked.find("there")) else {
                    return Vec::new();
                };
                vec![GrammarMark {
                    range: at..at + 5,
                    checked: start..start + 5,
                    text: "there".to_owned(),
                    message: String::new(),
                    suggestions: vec!["their".to_owned()],
                    word: false,
                    group: None,
                    group_name: String::new(),
                }]
            }),
            Rc::new(|_, _| {}),
        ));
    });
    open_sample_line(vcx, 0);
    let menu_at = |offset: usize, vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.open_context_menu_for(EditorTextRole::Original, offset, false, window, cx);
                p.context_menu().spelling_suggestions.clone()
            })
        })
    };
    panel.update(vcx, |p, cx| p.set_show_tags(false, cx));
    vcx.run_until_parked();
    assert_eq!(
        panel.read_with(vcx, |p, _| p.state().text().to_owned()),
        "Hi there"
    );
    assert!(menu_at(1, vcx).is_empty());
    assert_eq!(menu_at(8, vcx), ["their"]);

    let take = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| p.trigger_spelling_suggestion(0, window, cx))
        })
    };
    let stored = |vcx: &mut VisualTestContext| {
        panel.read_with(vcx, |p, _| {
            p.state().raw_text(EditorTextRole::Original).to_owned()
        })
    };
    assert!(take(vcx));
    assert_eq!(stored(vcx), "{\\i1}Hi{\\i0} their");
    assert!(!take(vcx), "the text is no longer the one that was checked");
    assert_eq!(stored(vcx), "{\\i1}Hi{\\i0} their");
    assert!(menu_at(8, vcx).is_empty());
}

#[gpui::test]
fn line_editor_text_size_updates_live_via_settings_ctrl_scroll_and_shortcuts(
    cx: &mut TestAppContext,
) {
    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);
    vcx.update(|window, cx| {
        window.activate_window();
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();

    let (base_line_height, base_caret_height, base_ime_height, text_center, metadata_point) = vcx
        .update(|window, cx| {
            let input = panel.read(cx).original_input().clone();
            let trans = panel.read(cx).translation_input().clone();
            assert_eq!(input.read(cx).font_size_points(), None);
            assert_eq!(trans.read(cx).font_size_points(), None);
            let bounds = input.read(cx).last_bounds().expect("drawn text box bounds");
            let caret = input.read(cx).caret_bounds().expect("drawn caret bounds");
            let ime = input.update(cx, |inp, cx| {
                inp.bounds_for_range(0..2, bounds, window, cx)
                    .expect("IME bounds")
            });
            let metadata_pt = point(bounds.center().x, bounds.bottom() + px(28.0));
            (
                input.read(cx).last_line_height(),
                caret.size.height,
                ime.size.height,
                bounds.center(),
                metadata_pt,
            )
        });

    vcx.update(|window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            s.set(ids::TEXT_EDITOR_FONT_SIZE, 24_i64, cx).unwrap();
        });
        window.draw(cx).clear(cx);
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let input = panel.read(cx).original_input().clone();
        let trans = panel.read(cx).translation_input().clone();
        assert_eq!(input.read(cx).font_size_points(), Some(24));
        assert_eq!(trans.read(cx).font_size_points(), Some(24));
        let bounds = input.read(cx).last_bounds().expect("scaled text bounds");
        let caret = input.read(cx).caret_bounds().expect("scaled caret bounds");
        let ime = input.update(cx, |inp, cx| {
            inp.bounds_for_range(0..2, bounds, window, cx)
                .expect("scaled IME bounds")
        });
        assert!(input.read(cx).last_line_height() > base_line_height);
        assert!(caret.size.height > base_caret_height);
        assert!(ime.size.height > base_ime_height);
        assert_eq!(caret.size.height, input.read(cx).last_line_height());
    });

    let stored_size = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .integer(ids::TEXT_EDITOR_FONT_SIZE, WindowId(0))
        })
    };

    vcx.simulate_event(ScrollEvent {
        position: text_center,
        delta: ScrollDelta::Lines(point(0.0, 3.0)),
        modifiers: Modifiers::control(),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 25);

    vcx.simulate_event(ScrollEvent {
        position: text_center,
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        modifiers: Modifiers::control(),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 24);

    vcx.simulate_event(ScrollEvent {
        position: text_center,
        delta: ScrollDelta::Lines(point(0.0, 3.0)),
        modifiers: Modifiers::none(),
        ..Default::default()
    });
    vcx.simulate_event(ScrollEvent {
        position: metadata_point,
        delta: ScrollDelta::Lines(point(0.0, 3.0)),
        modifiers: Modifiers::control(),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 24);

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |inp, cx| inp.focus(window, cx));
    });
    vcx.simulate_keystrokes("ctrl-=");
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 25);

    vcx.simulate_keystrokes("ctrl--");
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 24);

    vcx.simulate_keystrokes("ctrl-0");
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 0);
    vcx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let input = panel.read(cx).original_input().clone();
        assert_eq!(input.read(cx).font_size_points(), None);
        assert_eq!(input.read(cx).last_line_height(), base_line_height);
    });

    vcx.simulate_keystrokes("ctrl-=");
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 11);

    vcx.update(|window, cx| {
        CommandRegistry::dispatch_global(
            "EDITBOX_TEXT_SIZE_DECREASE",
            &serde_json::Value::Null,
            Some(window),
            cx,
        )
        .expect("decrease command runs");
    });
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 10);

    vcx.update(|_, cx| {
        let keymap = cx.global::<KeymapHandle>().0.clone();
        let increase_id =
            hikari_shell::hotkey_id_of("EDITBOX_TEXT_SIZE_INCREASE").expect("hotkey id");
        keymap.update(cx, |km, cx| {
            km.map_gesture(
                increase_id,
                "Alt-=",
                HotkeyWindow::Editor,
                HotkeyAnswer::SetAnyway,
                cx,
            );
        });
    });
    vcx.simulate_keystrokes("alt-=");
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 11);

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |s, cx| {
            s.set(ids::TEXT_EDITOR_FONT_SIZE, 72_i64, cx).unwrap();
        });
    });
    vcx.simulate_event(ScrollEvent {
        position: text_center,
        delta: ScrollDelta::Lines(point(0.0, 6.0)),
        modifiers: Modifiers::control(),
        ..Default::default()
    });
    vcx.run_until_parked();
    assert_eq!(stored_size(vcx), 72);
}

#[gpui::test]
fn locale_switch_updates_all_editor_aria_labels_and_details_row_gates_on_metadata(
    cx: &mut TestAppContext,
) {
    struct DetailsFormat;

    impl hikari_subtitle::NativeFormat for DetailsFormat {
        fn extension(&self) -> &'static str {
            "hss"
        }

        fn copy_of(
            &self,
            _parts: &hikari_subtitle::DocumentParts<hikari_subtitle::SharedLine>,
            _place: hikari_subtitle::SavePlace<'_>,
        ) -> Option<hikari_subtitle::NativeCopy> {
            None
        }

        fn lock_of(&self, _line: hikari_subtitle::LineId) -> Option<hikari_subtitle::LockReason> {
            None
        }

        fn locked_changes(
            &self,
            _before: &hikari_subtitle::Document<hikari_subtitle::SharedLine>,
            _after: &hikari_subtitle::Document<hikari_subtitle::SharedLine>,
        ) -> Vec<hikari_subtitle::LockedLine> {
            Vec::new()
        }
    }

    let (panel, vcx) = build_panel(cx);
    open_sample_line(vcx, 0);

    let all_fields = [
        EditorFocusField::LineText,
        EditorFocusField::TranslationText,
        EditorFocusField::Duration,
        EditorFocusField::Start,
        EditorFocusField::End,
        EditorFocusField::Layer,
        EditorFocusField::MarginLeft,
        EditorFocusField::MarginRight,
        EditorFocusField::MarginVertical,
        EditorFocusField::Actor,
        EditorFocusField::Effect,
        EditorFocusField::Speaker,
    ];
    let has_thai = |text: &str| text.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));

    vcx.update(|_, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        assert!(i18n.update(cx, |i18n, cx| i18n.set_language("th-TH", cx)));
    });
    vcx.run_until_parked();
    vcx.read(|cx| {
        let p = panel.read(cx);
        for field in [
            EditorFocusField::Start,
            EditorFocusField::End,
            EditorFocusField::Duration,
            EditorFocusField::Layer,
            EditorFocusField::Actor,
        ] {
            let label = p.field_aria_label(field, cx).expect("aria label");
            assert!(
                has_thai(&label),
                "expected Thai label for {field:?}, got {label}"
            );
        }
    });

    vcx.update(|_, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        assert!(i18n.update(cx, |i18n, cx| i18n.set_language("en", cx)));
    });
    vcx.run_until_parked();
    vcx.read(|cx| {
        let p = panel.read(cx);
        let en = hikari_i18n::I18n::bundled();
        for field in all_fields {
            let label = p.field_aria_label(field, cx).expect("aria label");
            assert!(
                !has_thai(&label) && !label.is_empty(),
                "stale Thai or empty aria_label for {field:?}: {label}"
            );
        }
        assert_eq!(
            p.field_aria_label(EditorFocusField::Start, cx).as_deref(),
            Some("Start")
        );
        assert_eq!(
            p.field_aria_label(EditorFocusField::End, cx).as_deref(),
            Some("End")
        );
        assert_eq!(
            p.field_aria_label(EditorFocusField::Layer, cx).as_deref(),
            Some(en.get("editor-layer").as_ref())
        );
        let inherited = p.field_a11y_description(EditorFocusField::MarginLeft, cx);
        assert!(
            inherited.contains("Inherited from style (10)"),
            "got inherited description: {inherited}"
        );
    });

    let open_hss_doc = |vcx: &mut VisualTestContext, translation: bool, with_speaker_meta: bool| {
        let script = if translation {
            TAGGED_ASS.replace("PlayResX", "TLMode: Yes\nTLMode Style: Sign\nPlayResX")
        } else {
            TAGGED_ASS.to_owned()
        };
        vcx.update(|_, cx| {
            let mut doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
            doc.set_native(Some(hikari_subtitle::NativeSource::new(DetailsFormat)));
            let line_id = doc.lines().next().unwrap().id;
            if let Some(line) = doc.line(line_id) {
                let mut edited = (**line).clone();
                edited.actor = b"Alice".to_vec();
                if with_speaker_meta {
                    hikari_subtitle::DetailsChange::speaker("Narrator").apply(&mut edited.details);
                }
                doc.replace_line(hikari_subtitle::SharedLine::new(edited));
            }
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
            let session = workspace.read(cx).session_entity(doc_id).unwrap();
            session.update(cx, |s, cx| s.set_selection(Selection::single(line_id), cx));
        });
        vcx.run_until_parked();
    };

    open_hss_doc(vcx, false, false);
    vcx.read(|cx| {
        assert!(!panel.read(cx).shows_details_row());
    });

    open_hss_doc(vcx, true, false);
    vcx.read(|cx| {
        assert!(panel.read(cx).shows_details_row());
    });

    open_hss_doc(vcx, false, true);
    vcx.read(|cx| {
        assert!(panel.read(cx).shows_details_row());
    });
}
