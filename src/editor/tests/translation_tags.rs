#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::time::Instant;

use gpui::{
    App, AppContext as _, Entity, EntityInputHandler as _, TestAppContext, VisualTestContext,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::{EditorFocusField, EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_editor_core::{
    EditorTextRole, MAX_TAG_TRANSFER_UNITS, RUN_ORDER_KEY, SplitTimeMode, TagColour,
    read_original_tags, to_utf16,
};
use hikari_seams::ServiceRegistry;
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle,
    InlineOverlayHandle, InlineOverlayHost, MediaSessionEntity, MediaSessionHandle,
    ServiceRegistryGlobal, SettingsEntity, SettingsHandle, SharedSessionEntity,
    SharedSessionHandle, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
};
use hikari_subtitle::LineId;

const TL_HEADER: &str = "\
[Script Info]
ScriptType: v4.00+
TLMode: Yes
TLMode Style: O

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Bold,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Italic,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,-1,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

const DEFAULT_TL_EVENTS: &str = "\
Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,\\fD,Gate
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama
Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,Tower
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Wieza
Dialogue: 0,0:00:05.00,0:00:06.00,O,,0,0,0,,{\\i1}Wall {\\b1}high
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,
";

const STYLED_HEADER: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
";

fn tl_script(events: &str) -> String {
    format!("{TL_HEADER}{events}")
}

fn styled_script(events: &str) -> String {
    format!("{STYLED_HEADER}{events}")
}

fn install_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);
    cx.set_global(ServiceRegistryGlobal::new(ServiceRegistry::new()));
    let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
    cx.set_global(SettingsHandle(settings.clone()));
    let i18n = cx.new(|cx| {
        let mut entity = I18nEntity::bundled();
        entity.bind_settings(&settings, WindowId(0), cx);
        entity
    });
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut entity = SharedSessionEntity::new();
        entity.bind_workspace(&workspace, cx);
        entity
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    let focus = cx.new(|_| EditorFocusEntity::new());
    cx.set_global(EditorFocusHandle(focus));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
}

fn build_panel(cx: &mut TestAppContext) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(install_globals);
    cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    })
}

fn open_ass(vcx: &mut VisualTestContext, script: &str, row: usize) {
    vcx.update(|_, cx| {
        let loaded = load_ass(script.as_bytes());
        let doc = SubtitleDocument::new(loaded.document);
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = ws.update(cx, |w, cx| w.create_unsaved(doc, cx));
        if let Some(session_entity) = ws.read(cx).session_entity(doc_id) {
            let target = session_entity
                .read(cx)
                .document()
                .lines()
                .nth(row)
                .map(|l| l.id);
            if let Some(id) = target {
                session_entity.update(cx, |s, cx| {
                    s.set_selection(Selection::single(id), cx);
                });
            }
        }
    });
    vcx.run_until_parked();
}

fn active_session(cx: &App) -> Entity<DocumentSessionEntity> {
    cx.global::<WorkspaceHandle>()
        .0
        .read(cx)
        .active_session_entity()
        .expect("active session")
}

fn type_translation(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, text: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).translation_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.replace_text_in_range(None, text, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn replace_translation(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, text: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).translation_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            let len = view.content().encode_utf16().count();
            view.select_utf16(0, len, Some(window), cx);
            view.replace_text_in_range(None, text, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn replace_original(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, text: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            let len = view.content().encode_utf16().count();
            view.select_utf16(0, len, Some(window), cx);
            view.replace_text_in_range(None, text, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn draft_translation(cx: &App) -> String {
    let s = active_session(cx);
    let bytes = s
        .read(cx)
        .draft_record()
        .map(|r| r.translation)
        .unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn draft_text(cx: &App) -> String {
    let s = active_session(cx);
    let bytes = s
        .read(cx)
        .draft_record()
        .map(|r| r.text)
        .unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

// parity: ShellTest::translationModeStacksOriginalAboveTranslated
#[gpui::test]
fn translation_mode_stacks_original_above_translated(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        0,
    );

    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert!(p.state().translation_mode());
        assert_eq!(p.original_input().read(cx).content(), "Gate");
        assert_eq!(p.translation_input().read(cx).content(), "");
    });

    type_translation(vcx, &panel, "Brama");
    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).translation_input().read(cx).content(),
            "Brama"
        );
        assert!(panel.update(cx, |p, cx| p.commit(true, cx)));
        let s = active_session(cx);
        let encoded = encode_ass(s.read(cx).parts(), SaveOptions::default());
        let text = String::from_utf8_lossy(&encoded);
        assert!(
            text.contains(
                "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n"
            ),
            "{text}"
        );
    });
}

// parity: ShellTest::translationButtonsFollowTheLegacyEditBox
#[gpui::test]
fn translation_buttons_follow_the_legacy_edit_box(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        "[Script Info]\nTLMode: Yes\nTLMode Style: O\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate {\\i1}keeper\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "Gate keeper"
        );
        let orig = panel.read(cx).original_input().clone();
        orig.update(cx, |v, cx| v.select_utf16(5, 11, Some(window), cx));

        assert!(panel.update(cx, |p, cx| {
            p.paste_selection_to_translation(Some(window), cx)
        }));
        assert_eq!(
            panel.read(cx).translation_input().read(cx).content(),
            "keeper"
        );
        assert_eq!(
            panel.read(cx).translation_input().read(cx).cursor_utf16(),
            6
        );

        assert!(panel.update(cx, |p, cx| p.paste_all_to_translation(cx)));
        assert_eq!(draft_translation(cx), "Gate {\\i1}keeper");

        assert!(panel.update(cx, |p, cx| p.comment_out_original(cx)));
        assert_eq!(draft_text(cx), "{Gate {\\i1}keeper}");
    });
}

// parity: ShellTest::notConfirmedFlipsTheSelectedLines
#[gpui::test]
fn not_confirmed_flips_the_selected_lines(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 0);

    vcx.update(|_, cx| {
        assert!(panel.read(cx).state().unconfirmed());
        let s = active_session(cx);
        let all: BTreeSet<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let first = *all.iter().next().unwrap();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(first),
                    selected: all,
                    anchor: Some(first),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let s = active_session(cx);
        assert_eq!(s.read(cx).selection().selected.len(), 3);
        let steps = s.read(cx).session().history_size();
        assert!(panel.update(cx, |p, cx| p.toggle_unconfirmed(cx)));
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        assert_eq!(
            s.read(cx).history_steps().last().unwrap().name.as_slice(),
            b"Mark unconfirmed"
        );
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert!(!lines[0].unconfirmed);
        assert!(lines[1].unconfirmed);
        assert!(lines[2].unconfirmed);
        assert!(!panel.read(cx).state().unconfirmed());

        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert!(panel.read(cx).state().unconfirmed());
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert!(lines[0].unconfirmed);
        assert!(!lines[1].unconfirmed);
    });
}

// parity: ShellTest::markUnconfirmedIsItsOwnStep
#[gpui::test]
fn mark_unconfirmed_is_its_own_step(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 1);

    let (line1_id, steps_before) = vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "Tower");
        let s = active_session(cx);
        let line1 = s.read(cx).document().lines().nth(1).unwrap();
        assert!(!line1.unconfirmed);
        let id = line1.id;

        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| {
            v.focus(window, cx);
            v.select_utf16(5, 5, Some(window), cx);
            v.replace_text_in_range(None, "s", window, cx);
        });
        (id, s.read(cx).session().history_size())
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let s = active_session(cx);
        assert!(s.read(cx).draft_line().is_some());
        assert!(panel.update(cx, |p, cx| p.toggle_unconfirmed_and_advance(cx)));
        assert_eq!(s.read(cx).session().history_size(), steps_before + 2);
        assert_eq!(
            s.read(cx).history_steps().last().unwrap().name.as_slice(),
            b"Mark unconfirmed"
        );
        let line1 = s.read(cx).document().lines().nth(1).unwrap();
        assert!(line1.unconfirmed);
        assert_eq!(line1.translation.as_slice(), b"Wiezas");
        assert_ne!(s.read(cx).selection().active, Some(line1_id));

        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        let line1 = s.read(cx).document().lines().nth(1).unwrap();
        assert!(!line1.unconfirmed);
        assert_eq!(line1.translation.as_slice(), b"Wiezas");
    });
}

// parity: ShellTest::splitHereSplitsTheLineAtTheCaret
#[gpui::test]
fn split_here_splits_the_line_at_the_caret(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}one {\\i1}two\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,three four\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.select_utf16(2, 2, Some(window), cx));
        assert!(!panel.read(cx).can_split_here(EditorTextRole::Original, cx));

        input.update(cx, |v, cx| v.select_utf16(9, 9, Some(window), cx));
        assert!(panel.read(cx).can_split_here(EditorTextRole::Original, cx));
        assert!(panel.update(cx, |p, cx| {
            p.split_line_here(EditorTextRole::Original, SplitTimeMode::Estimate, cx)
        }));
        let s = active_session(cx);
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text.as_slice(), b"{\\b1}one");
        assert_eq!(lines[1].text.as_slice(), b"{\\b1\\i1}two");
        assert_eq!(lines[0].end.value.microseconds(), 500_000);
        assert_eq!(lines[1].start.value.microseconds(), 500_000);
        assert_eq!(
            s.read(cx).history_steps().last().unwrap().name.as_slice(),
            b"Splitting lines"
        );
        assert_eq!(s.read(cx).selection().active, Some(lines[0].id));

        panel.update(cx, |p, cx| {
            p.next_line(2, cx);
        });
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "three four"
        );
        input.update(cx, |v, cx| v.select_utf16(0, 0, Some(window), cx));
        assert!(!panel.update(cx, |p, cx| {
            p.split_line_here(EditorTextRole::Original, SplitTimeMode::Estimate, cx)
        }));
        assert_eq!(
            panel.read(cx).editor_problem_text(cx),
            "Nothing to split: both halves need text."
        );

        input.update(cx, |v, cx| v.select_utf16(6, 6, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.split_line_here(EditorTextRole::Original, SplitTimeMode::Estimate, cx)
        }));
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[2].text.as_slice(), b"three");
        assert_eq!(lines[3].text.as_slice(), b"four");
        assert_eq!(lines[2].end.value.microseconds(), 2_560_000);
    });
}

// parity: ShellTest::theLineAsItWasShowsRevertsAndInserts
#[gpui::test]
fn the_line_as_it_was_shows_reverts_and_inserts(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script(
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,one two\n\
             Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,three\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        assert!(!panel.read(cx).state().show_as_it_was());
        assert!(!panel.read(cx).state().changed_since_active());

        panel.update(cx, |p, cx| p.set_show_as_it_was(true, cx));
        assert!(panel.read(cx).state().show_as_it_was());
        assert!(
            cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .boolean(ids::EDITOR_SHOW_AS_IT_WAS, WindowId(0))
        );
        assert_eq!(
            panel.read(cx).as_it_was_html(EditorTextRole::Original),
            "one two"
        );
    });

    replace_original(vcx, &panel, "one three");
    vcx.update(|window, cx| {
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        let s = active_session(cx);
        let steps = s.read(cx).session().history_size();
        assert!(panel.read(cx).state().changed_since_active());
        let diff = panel.read(cx).as_it_was_html(EditorTextRole::Original);
        assert!(
            diff.contains("<s>two</s>") && diff.contains("<span>three</span>"),
            "{diff}"
        );

        assert!(panel.update(cx, |p, cx| p.revert_line(cx)));
        assert_eq!(
            s.read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .text
                .as_slice(),
            b"one two"
        );
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        assert_eq!(
            s.read(cx).history_steps().last().unwrap().name.as_slice(),
            b"Reverting the line"
        );

        assert!(!panel.update(cx, |p, cx| p.revert_line(cx)));
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        assert_eq!(
            panel.read(cx).editor_problem_text(cx),
            "Nothing to revert: the line is as it was."
        );

        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.select_utf16(0, 7, Some(window), cx);
            v.replace_text_in_range(None, "one", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let s = active_session(cx);
        let steps = s.read(cx).session().history_size();
        assert!(panel.update(cx, |p, cx| p.revert_line(cx)));
        assert_eq!(s.read(cx).session().history_size(), steps);
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "one two"
        );

        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "one three"
        );
        assert!(
            panel
                .read(cx)
                .as_it_was_html(EditorTextRole::Original)
                .contains("<s>two</s>")
        );

        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.select_utf16(3, 3, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.insert_as_it_was(EditorTextRole::Original, Some(window), cx)
        }));
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "oneone two three"
        );

        panel.update(cx, |p, cx| {
            p.commit(false, cx);
            p.next_line(1, cx);
        });
        assert_eq!(panel.read(cx).original_input().read(cx).content(), "three");
        assert_eq!(
            panel.read(cx).as_it_was_html(EditorTextRole::Original),
            "three"
        );
        assert!(!panel.read(cx).state().changed_since_active());

        panel.update(cx, |p, cx| p.set_show_as_it_was(false, cx));
        assert!(
            !cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .boolean(ids::EDITOR_SHOW_AS_IT_WAS, WindowId(0))
        );
    });
}

// parity: ShellTest::theLineAsItWasIsNotDiffedWhileHidden
#[gpui::test]
fn the_line_as_it_was_is_not_diffed_while_hidden(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &styled_script("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,one two\n"),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_as_it_was(false, cx));
        assert_eq!(panel.read(cx).as_it_was_html(EditorTextRole::Original), "");
    });

    replace_original(vcx, &panel, &"one three ".repeat(500));
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).as_it_was_html(EditorTextRole::Original), "");
    });

    replace_original(vcx, &panel, "one three");
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_as_it_was(true, cx));
        let diff = panel.read(cx).as_it_was_html(EditorTextRole::Original);
        assert!(diff.contains("<s>two</s>") && diff.contains("<span>three</span>"));
        panel.update(cx, |p, cx| p.set_show_as_it_was(false, cx));
        assert_eq!(panel.read(cx).as_it_was_html(EditorTextRole::Original), "");
    });
}

// parity: ShellTest::tagsFromOriginalAreCarriedToTheTranslation
#[gpui::test]
fn tags_from_original_are_carried_to_the_translation(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);

    vcx.update(|_, cx| {
        assert!(panel.read(cx).state().move_tags());
        assert_eq!(
            panel.read(cx).original_input().read(cx).content(),
            "{\\i1}Wall {\\b1}high"
        );
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "");
        assert!(active_session(cx).read(cx).draft_line().is_none());
        assert_eq!(panel.read(cx).video_text(), "{\\i1}Wall {\\b1}high");
    });

    type_translation(vcx, &panel, "X");
    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "X");
        assert_eq!(draft_text(cx), "{\\i1}Wall {\\b1}high");
        assert_eq!(draft_translation(cx), "{\\i1}X");
        assert_eq!(panel.read(cx).video_text(), "{\\i1}X");
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));

        let s = active_session(cx);
        let steps = s.read(cx).session().history_size();
        assert!(panel.update(cx, |p, cx| p.choose_alignment(8, cx)));
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        assert_eq!(s.read(cx).session().history_size(), steps + 1);
        let line2 = s.read(cx).document().lines().nth(2).unwrap();
        assert_eq!(line2.text.as_slice(), b"{\\an8\\i1}Wall {\\b1}high");
        assert_eq!(line2.translation.as_slice(), b"{\\an8\\i1}X");
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "X");

        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(1, 1, Some(window), cx));
        panel.update(cx, |p, cx| p.set_move_tags(false, Some(window), cx));
        assert!(
            !cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .boolean(ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL, WindowId(0))
        );
        assert_eq!(
            panel.read(cx).translation_input().read(cx).content(),
            "{\\an8\\i1}X"
        );
        assert_eq!(
            panel.read(cx).translation_input().read(cx).cursor_utf16(),
            10
        );

        panel.update(cx, |p, cx| p.set_move_tags(true, Some(window), cx));
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "X");
        assert_eq!(
            panel.read(cx).translation_input().read(cx).cursor_utf16(),
            1
        );
    });

    type_translation(vcx, &panel, "YZ");
    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "XYZ");
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| {
            v.focus(window, cx);
            v.select_utf16(1, 2, Some(window), cx);
        });
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
            p.toggle_format_tag('i', Some(window), cx);
        });
        assert_eq!(draft_translation(cx), "{\\an8\\i1}X{\\i0}Y{\\i1}Z");
    });
}

// parity: ShellTest::tagsFromOriginalRunsArePlacedOnTheTranslation
#[gpui::test]
fn tags_from_original_runs_are_placed_on_the_translation(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "high");
        assert_eq!(runs[0].kind, "Bold");
        assert!(!runs[0].placed);
    });

    replace_translation(vcx, &panel, "Mur wysoki");
    vcx.update(|window, cx| {
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(4, 10, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        assert_eq!(draft_translation(cx), "{\\i1}Mur {\\b1}wysoki");
        let runs = panel.read(cx).tag_runs(cx);
        assert!(runs[0].placed);
        assert_eq!(runs[0].start, Some(4));
        assert_eq!(runs[0].end, Some(10));
    });
}

// parity: ShellTest::tagsFromOriginalUnderlineEveryRowOfAWrappedRun
#[gpui::test]
fn tags_from_original_underline_every_row_of_a_wrapped_run(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    let long_words = "very long wrapped translated line ".repeat(6);
    replace_translation(vcx, &panel, &long_words);

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let len = long_words.encode_utf16().count();
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, len, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        let runs = panel.read(cx).tag_runs(cx);
        assert!(runs[0].placed);
        assert_eq!(runs[0].start, Some(0));
        assert_eq!(runs[0].end, Some(len));
    });
}

// parity: ShellTest::tagsFromOriginalChipShowsWhatTheRunGives
#[gpui::test]
fn tags_from_original_chip_shows_what_the_run_gives(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\b1\\i1}a {\\b0}plain{\\b1} c {\\i0}upright{\\i1} d\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "plain");
        assert!(!runs[0].bold && runs[0].italic);
        assert_eq!(runs[1].text, "upright");
        assert!(runs[1].bold && !runs[1].italic);
    });
}

// parity: ShellTest::tagsFromOriginalSuggestsUnchangedRunText
#[gpui::test]
fn tags_from_original_suggests_unchanged_run_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));

    replace_translation(vcx, &panel, "Mur high");
    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs[0].suggested_start, Some(4));
        assert_eq!(runs[0].suggested_end, Some(8));
    });

    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Mur {\\b1}high");
        let runs = panel.read(cx).tag_runs(cx);
        assert!(runs[0].placed);
        assert_eq!(runs[0].suggested_start, None);

        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(4, 8, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        assert_eq!(draft_translation(cx), "{\\i1}Mur high");
        assert_eq!(panel.read(cx).tag_runs(cx)[0].suggested_start, Some(4));
    });

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).tag_runs(cx)[0].suggested_start, None);
        assert_eq!(draft_translation(cx), "{\\i1}Mur high");
    });

    replace_original(vcx, &panel, "Walls high");
    vcx.update(|_, cx| {
        assert_eq!(draft_text(cx), "{\\i1}Walls {\\b1}high");
        assert_eq!(panel.read(cx).tag_runs(cx)[0].suggested_start, Some(4));
    });
}

// parity: ShellTest::tagsFromOriginalFollowEdits
#[gpui::test]
fn tags_from_original_follow_edits(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));

    replace_translation(vcx, &panel, "Mur wysoki");
    vcx.update(|window, cx| {
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(4, 10, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        assert_eq!(draft_translation(cx), "{\\i1}Mur {\\b1}wysoki");
    });

    replace_translation(vcx, &panel, "Duzy Mur wysoki");
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Duzy Mur {\\b1}wysoki");
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs[0].start, Some(9));
        assert_eq!(runs[0].end, Some(15));
    });
}

// parity: ShellTest::tagsFromOriginalFollowTheStyle
#[gpui::test]
fn tags_from_original_follow_the_style(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}word{\\b0} b\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "word");
        assert!(panel.update(cx, |p, cx| p.choose_style("Bold", cx)));
        let bold_runs = panel.read(cx).tag_runs(cx);
        assert_eq!(bold_runs.len(), 1);
        assert_eq!(bold_runs[0].text.trim(), "b");
        assert!(panel.update(cx, |p, cx| p.choose_style("Default", cx)));
        let back_runs = panel.read(cx).tag_runs(cx);
        assert_eq!(back_runs.len(), 1);
        assert_eq!(back_runs[0].text, "word");
    });
}

// parity: ShellTest::tagsFromOriginalKeepsAnAmbiguousRunInTheFile
#[gpui::test]
fn tags_from_original_keeps_an_ambiguous_run_in_the_file(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}one{\\b0} {\\b1}two{\\b0}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,alpha beta\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, 5, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(2, Some(window), cx)
        }));
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));

        let s = active_session(cx);
        let line0 = s.read(cx).document().lines().next().unwrap();
        assert!(
            line0
                .extra
                .iter()
                .any(|e| e.key == RUN_ORDER_KEY.as_bytes())
        );
        let runs = panel.read(cx).tag_runs(cx);
        assert!(!runs[0].placed);
        assert!(runs[1].placed);
        assert_eq!(runs[1].start, Some(0));
    });
}

// parity: ShellTest::tagsFromOriginalShownDeletingARunTakesItsTags
#[gpui::test]
fn tags_from_original_shown_deleting_a_run_takes_its_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}bold{\\b0} c\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x {\\b1}y{\\b0} z\n",
        ),
        0,
    );

    replace_translation(vcx, &panel, "x  z");
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "x  z");
        assert!(!panel.read(cx).tag_runs(cx)[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalShownDeletingAnOpenRunTakesItsTags
#[gpui::test]
fn tags_from_original_shown_deleting_an_open_run_takes_its_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    replace_translation(vcx, &panel, "Mur {\\b1}wysoki");
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Mur {\\b1}wysoki");
        assert!(panel.read(cx).tag_runs(cx)[0].placed);
    });
    replace_translation(vcx, &panel, "Mur ");
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Mur ");
        assert!(!panel.read(cx).tag_runs(cx)[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalOwnFormattingKeepsThePlacedRun
#[gpui::test]
fn tags_from_original_own_formatting_keeps_the_placed_run(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));

    replace_translation(vcx, &panel, "Mur wysoki");
    vcx.update(|window, cx| {
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(4, 10, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        trans.update(cx, |v, cx| v.select_utf16(0, 3, Some(window), cx));
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
            p.toggle_format_tag('u', Some(window), cx);
        });
        assert!(panel.read(cx).tag_runs(cx)[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalEscapeKeepsTheRunNumbers
#[gpui::test]
fn tags_from_original_escape_keeps_the_run_numbers(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}one{\\b0} {\\b1}two{\\b0}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,alpha beta\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, 5, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(2, Some(window), cx)
        }));
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        assert!(panel.read(cx).tag_runs(cx)[1].placed);
    });

    type_translation(vcx, &panel, "!");
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.discard(cx));
        let runs = panel.read(cx).tag_runs(cx);
        assert!(!runs[0].placed);
        assert!(runs[1].placed);
    });
}

// parity: ShellTest::tagsFromOriginalEqualRunNumbersOnTheSameText
#[gpui::test]
fn tags_from_original_equal_run_numbers_on_the_same_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,p {\\b1}a{\\b0} x {\\b1}b{\\b0}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one two\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, 3, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(2, Some(window), cx)
        }));
        trans.update(cx, |v, cx| v.select_utf16(4, 7, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs[0].start, Some(4));
        assert_eq!(runs[1].start, Some(0));
    });
}

// parity: ShellTest::tagsFromOriginalFollowAStyleEdit
#[gpui::test]
fn tags_from_original_follow_a_style_edit(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\i1}word{\\i0} b\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "word");
        assert!(panel.update(cx, |p, cx| p.choose_style("Italic", cx)));
        let italic_runs = panel.read(cx).tag_runs(cx);
        assert_eq!(italic_runs.len(), 1);
        assert_eq!(italic_runs[0].text.trim(), "b");
        assert!(!italic_runs[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalCaretPastTheCarriedBlock
#[gpui::test]
fn tags_from_original_caret_past_the_carried_block(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    type_translation(vcx, &panel, "Hello");

    vcx.update(|window, cx| {
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(2, 2, Some(window), cx));
        panel.update(cx, |p, cx| p.set_move_tags(false, Some(window), cx));
        assert_eq!(
            panel.read(cx).translation_input().read(cx).content(),
            "{\\i1}Hello"
        );
        assert_eq!(
            panel.read(cx).translation_input().read(cx).cursor_utf16(),
            7
        );
    });
}

// parity: ShellTest::tagsFromOriginalCaretPastCarriedLeadingSpaces
#[gpui::test]
fn tags_from_original_caret_past_carried_leading_spaces(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,  {\\i1}Wall\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );
    type_translation(vcx, &panel, "Mur");

    vcx.update(|window, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Mur");
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(1, 1, Some(window), cx));
        panel.update(cx, |p, cx| p.set_move_tags(false, Some(window), cx));
        assert_eq!(
            panel.read(cx).translation_input().read(cx).cursor_utf16(),
            6
        );
    });
}

// parity: ShellTest::tagsFromOriginalCaretSearchIsLinear
#[gpui::test]
fn tags_from_original_caret_search_is_linear(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let body = "word ".repeat(200);
    open_ass(
        vcx,
        &tl_script(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{{\\i1}}{body}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n"
        )),
        0,
    );
    type_translation(vcx, &panel, &body);

    vcx.update(|window, cx| {
        let start = Instant::now();
        for _ in 0..20 {
            panel.update(cx, |p, cx| p.set_move_tags(false, Some(window), cx));
            panel.update(cx, |p, cx| p.set_move_tags(true, Some(window), cx));
        }
        assert!(start.elapsed().as_millis() < 2_000);
    });
}

// parity: ShellTest::tagsFromOriginalGoneTakesTheCarriedTags
#[gpui::test]
fn tags_from_original_gone_takes_the_carried_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    type_translation(vcx, &panel, "Mur");

    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "{\\i1}Mur");
    });

    replace_original(vcx, &panel, "Plain");
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "Mur");
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "Mur");
    });
}

// parity: ShellTest::tagsFromOriginalRedoKeepsTheCarriedTags
#[gpui::test]
fn tags_from_original_redo_keeps_the_carried_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    type_translation(vcx, &panel, "Mur");

    vcx.update(|window, cx| {
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        assert!(panel.update(cx, |p, cx| p.undo_in_editor(window, cx)));
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "");
        assert!(panel.update(cx, |p, cx| p.redo_in_editor(window, cx)));
        assert_eq!(panel.read(cx).translation_input().read(cx).content(), "Mur");
        let line2 = active_session(cx)
            .read(cx)
            .document()
            .lines()
            .nth(2)
            .unwrap();
        assert_eq!(line2.translation.as_slice(), b"{\\i1}Mur");
    });
}

// parity: ShellTest::tagsFromOriginalManyLinesRecarryInLinearTime
#[gpui::test]
fn tags_from_original_many_lines_recarry_in_linear_time(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let mut events = String::new();
    for i in 0..200 {
        events.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{{\\i1}}Orig {i}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\i1}}Trans {i}\n"
        ));
    }
    open_ass(vcx, &tl_script(&events), 0);

    let start = Instant::now();
    replace_original(vcx, &panel, "{\\b1}Orig 0");
    assert!(start.elapsed().as_millis() < 2_000);
    vcx.update(|_, cx| {
        assert_eq!(draft_translation(cx), "{\\b1}Trans 0");
    });
}

// parity: ShellTest::tagsFromOriginalDialogKeepsThePlacedRun
#[gpui::test]
fn tags_from_original_dialog_keeps_the_placed_run(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));
    replace_translation(vcx, &panel, "Mur wysoki");

    vcx.update(|window, cx| {
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(4, 10, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        trans.update(cx, |v, cx| v.select_utf16(0, 3, Some(window), cx));
        panel.update(cx, |p, cx| {
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
            p.open_colour_dialog(1, cx);
            p.preview_colour(TagColour::rgba_ass(255, 0, 0, 0), cx);
            p.end_dialog(true, cx);
        });
        assert!(panel.read(cx).tag_runs(cx)[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalNoRunAcrossOwnTags
#[gpui::test]
fn tags_from_original_no_run_across_own_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);
    replace_translation(vcx, &panel, "a {\\u1}b{\\u0} c");

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, 5, Some(window), cx));
        assert!(!panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
    });
}

// parity: ShellTest::tagsFromOriginalKeepEachSelectedTranslation
#[gpui::test]
fn tags_from_original_keep_each_selected_translation(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 0);

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let mut selected = BTreeSet::new();
        selected.insert(ids[0]);
        selected.insert(ids[1]);
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.choose_style("Bold", cx)));
        let lines: Vec<_> = active_session(cx).read(cx).document().lines().collect();
        assert_eq!(lines[0].translation.as_slice(), b"Brama");
        assert_eq!(lines[1].translation.as_slice(), b"Wieza");
    });
}

// parity: ShellTest::tagsFromOriginalUntranslatedActiveLineCarriesTheOthers
#[gpui::test]
fn tags_from_original_untranslated_active_line_carries_the_others(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let mut selected = BTreeSet::new();
        selected.insert(ids[1]);
        selected.insert(ids[2]);
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[2]),
                    selected,
                    anchor: Some(ids[2]),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.choose_alignment(8, cx)));
        let lines: Vec<_> = active_session(cx).read(cx).document().lines().collect();
        assert_eq!(lines[1].translation.as_slice(), b"{\\an8}Wieza");
        assert_eq!(lines[2].text.as_slice(), b"{\\an8\\i1}Wall {\\b1}high");
    });
}

// parity: ShellTest::tagsFromOriginalSeveralLinesKeepThePlacedRun
#[gpui::test]
fn tags_from_original_several_lines_keep_the_placed_run(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1}Wall {\\b1}high\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Mur {\\b1}wysoki\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,{\\i1}Gate {\\b1}wide\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\i1}Brama {\\b1}szeroka\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let selected: BTreeSet<LineId> = ids.iter().copied().collect();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: None,
                },
                cx,
            );
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.choose_alignment(8, cx)));
        assert!(panel.read(cx).tag_runs(cx)[0].placed);
        let lines: Vec<_> = active_session(cx).read(cx).document().lines().collect();
        assert!(String::from_utf8_lossy(&lines[0].translation).contains("\\b1"));
        assert!(String::from_utf8_lossy(&lines[1].translation).contains("\\b1"));
    });
}

// parity: ShellTest::tagsFromOriginalSeveralLinesInsertAtTheVisibleCaret
#[gpui::test]
fn tags_from_original_several_lines_insert_at_the_visible_caret(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1}One\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Alpha\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,{\\i1}Two\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\i1}Beta\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let selected: BTreeSet<LineId> = ids.iter().copied().collect();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: None,
                },
                cx,
            );
        });
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(0, 0, Some(window), cx));
        panel.update(cx, |p, cx| {
            let _ = p.add_tag_button(
                "Blur".into(),
                "\\blur2".into(),
                hikari_editor_core::TagButtonType::AtStart,
                String::new(),
                cx,
            );
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
            assert!(p.trigger_tag_button(0, Some(window), cx));
        });
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert!(String::from_utf8_lossy(&lines[0].translation).contains("\\blur2"));
        assert!(String::from_utf8_lossy(&lines[1].translation).contains("\\blur2"));
    });
}

// parity: ShellTest::tagsFromOriginalSeveralLinesInsertPastAShorterText
#[gpui::test]
fn tags_from_original_several_lines_insert_past_a_shorter_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1}Longer\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}LongerText\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,{\\i1}Short\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\i1}Hi\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        let s = active_session(cx);
        let ids: Vec<LineId> = s.read(cx).document().lines().map(|l| l.id).collect();
        let selected: BTreeSet<LineId> = ids.iter().copied().collect();
        s.update(cx, |doc, cx| {
            doc.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: None,
                },
                cx,
            );
        });
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(10, 10, Some(window), cx));
        panel.update(cx, |p, cx| {
            let _ = p.add_tag_button(
                "Note".into(),
                "!".into(),
                hikari_editor_core::TagButtonType::PlainText,
                String::new(),
                cx,
            );
            p.focus_field(EditorFocusField::TranslationText, Some(window), cx);
            assert!(p.trigger_tag_button(0, Some(window), cx));
        });
        let lines: Vec<_> = s.read(cx).document().lines().collect();
        assert!(String::from_utf8_lossy(&lines[0].translation).ends_with('!'));
        assert!(String::from_utf8_lossy(&lines[1].translation).ends_with('!'));
    });
}

// parity: ShellTest::tagsFromOriginalReadsOverridesAsLibassDoes
#[gpui::test]
fn tags_from_original_reads_overrides_as_libass_does(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\ b 1}a {\\i1}mid{\\i0} b\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "mid");
        assert!(runs[0].italic);
    });
}

// parity: ShellTest::tagsFromOriginalPastTheReadersLimits
#[gpui::test]
fn tags_from_original_past_the_readers_limits(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    let huge = "a".repeat(MAX_TAG_TRANSFER_UNITS * 3 + 32);
    open_ass(
        vcx,
        &tl_script(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{{\\i1}}{huge}\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n"
        )),
        0,
    );

    vcx.update(|_, cx| {
        assert!(panel.read(cx).tag_runs(cx).is_empty());
    });
}

// parity: ShellTest::tagsFromOriginalPlacementReadsBackOverItsOwnText
#[gpui::test]
fn tags_from_original_placement_reads_back_over_its_own_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}bold{\\b0} b\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x target y\n",
        ),
        0,
    );

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
        let trans = panel.read(cx).translation_input().clone();
        trans.update(cx, |v, cx| v.select_utf16(2, 8, Some(window), cx));
        assert!(panel.update(cx, |p, cx| {
            p.place_run_in_translation(1, Some(window), cx)
        }));
        let runs = panel.read(cx).tag_runs(cx);
        assert!(runs[0].placed);
        assert_eq!(runs[0].start, Some(2));
        assert_eq!(runs[0].end, Some(8));
    });
}

// parity: ShellTest::tagsFromOriginalOnAKaraokeLine
#[gpui::test]
fn tags_from_original_on_a_karaoke_line(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,{\\i1\\k20}ka{\\k30}ra\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    type_translation(vcx, &panel, "song");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).tag_runs(cx).is_empty());
        assert_eq!(draft_translation(cx), "{\\i1}song");
    });
}

// parity: ShellTest::tagsFromOriginalPasteAllAndOwnTags
#[gpui::test]
fn tags_from_original_paste_all_and_own_tags(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(vcx, &tl_script(DEFAULT_TL_EVENTS), 2);

    vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.paste_all_to_translation(cx)));
        assert_eq!(draft_translation(cx), "{\\i1}Wall {\\b1}high");
        assert!(panel.read(cx).tag_runs(cx)[0].placed);
    });
}

// parity: ShellTest::tagsFromOriginalMissingStyleUsesTheFirstStyle
#[gpui::test]
fn tags_from_original_missing_style_uses_the_first_style(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: FirstBold,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}same{\\b0} b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,NoSuchStyle,,0,0,0,,\n",
        0,
    );

    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "b");
        assert!(!runs[0].bold);
    });
}

// parity: ShellTest::tagsFromOriginalRunTextIsPlainText
#[gpui::test]
fn tags_from_original_run_text_is_plain_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_ass(
        vcx,
        &tl_script(
            "Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,a {\\b1}<b>raw</b>{\\b0} c\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\n",
        ),
        0,
    );

    vcx.update(|_, cx| {
        let runs = panel.read(cx).tag_runs(cx);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "<b>raw</b>");
        let tags = read_original_tags(&to_utf16("a {\\b1}<b>raw</b>{\\b0} c"), None, &[]);
        assert_eq!(tags.runs.len(), 1);
    });
}
