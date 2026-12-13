#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Entity, EntityInputHandler as _, Focusable as _, Keystroke,
    TestAppContext, VisualTestContext,
};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::{
    EditorPanel, GRID_ALIGN_DISTRIBUTE_ICON_ROLE, PHANTOM_KEEP_END_ICON_ROLE,
    PHANTOM_KEEP_START_ICON_ROLE, TagListPopup, TextMenuAction, add_tag_button_label,
    bind_ass_input_keys, folded_alignment_label, register_editor_panel, tag_strip_more_label,
};
use hikari_editor_core::{
    EditorTextRole, PluginSnippet, SyntaxRole, TagButtonType, TagListOptions, TextState,
};
use hikari_seams::{
    ServiceError, ServiceRegistry, SpellCheckStatus, SpellChecker, SpellMark, SpellMarkKind,
    SpellWordTier,
};
use hikari_settings::{Defaults, WindowId, ids};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, ServiceRegistryGlobal,
    SettingsEntity, SettingsHandle, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
    WorkspaceHandle, install_shell_globals,
};
use hikari_subtitle::SubtitleFormat;

const EPISODE_ASS: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second
";

struct TestSpellChecker;

impl SpellChecker for TestSpellChecker {
    fn ready(&self) -> bool {
        true
    }

    fn generation(&self) -> u64 {
        1
    }

    fn check_word(&self, word: &str) -> bool {
        !matches!(word, "wrold" | "Teh")
    }

    fn check_text_into(
        &self,
        text: &str,
        _format: SubtitleFormat,
        check_spelling: bool,
        _wait: bool,
        out: &mut Vec<SpellMark>,
    ) -> SpellCheckStatus {
        if !check_spelling {
            return SpellCheckStatus::Ready;
        }
        let mut idx = 0;
        let bytes = text.as_bytes();
        while idx < bytes.len() {
            if bytes[idx] == b'{' {
                while idx < bytes.len() && bytes[idx] != b'}' {
                    idx += 1;
                }
                idx = (idx + 1).min(bytes.len());
                continue;
            }
            if bytes[idx].is_ascii_alphabetic() {
                let start = idx;
                while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
                    idx += 1;
                }
                let word = &text[start..idx];
                if !self.check_word(word) {
                    out.push(SpellMark {
                        range: start..idx,
                        kind: SpellMarkKind::Misspelled,
                    });
                }
            } else {
                idx += 1;
            }
        }
        SpellCheckStatus::Ready
    }

    fn suggestions(&self, word: &str, _neighbours: &[&str], max: usize) -> Vec<String> {
        let list: Vec<String> = match word {
            "wrold" => vec!["world".to_owned()],
            "Teh" => vec!["The".to_owned()],
            _ => Vec::new(),
        };
        list.into_iter().take(max).collect()
    }

    fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        true
    }

    fn remove_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        true
    }

    fn available_languages(&self) -> Vec<String> {
        vec!["en_US".to_owned()]
    }

    fn active_language(&self) -> Option<String> {
        Some("en_US".to_owned())
    }

    fn set_language(&self, _lang: &str) -> Result<(), ServiceError> {
        Ok(())
    }
}

fn install_editor_globals(cx: &mut App, with_spellchecker: bool) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);

    let mut registry = ServiceRegistry::new();
    if with_spellchecker {
        registry = registry.with_spell_checker(Arc::new(TestSpellChecker));
    }
    cx.set_global(ServiceRegistryGlobal::new(registry));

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

fn open_script(vcx: &mut VisualTestContext, script: &str, row: usize) {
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

fn build_panel(
    cx: &mut TestAppContext,
    with_spellchecker: bool,
) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(|cx| install_editor_globals(cx, with_spellchecker));
    let (panel, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    (panel, vcx)
}

fn line_text(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>) -> String {
    vcx.update(|_, cx| {
        panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    })
}

fn type_str(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, s: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.replace_text_in_range(None, s, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn send_preedit(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, s: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.replace_and_mark_text_in_range(None, s, None, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn send_commit(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, s: &str) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.replace_text_in_range(None, s, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn focus_and_place(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>, pos_u16: usize) {
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(pos_u16, pos_u16, Some(window), cx);
        });
    });
    vcx.run_until_parked();
}

fn dispatch_key(vcx: &mut VisualTestContext, spec: &'static str) {
    let ks = Keystroke::parse(spec).expect("valid keystroke");
    vcx.update(|window, cx| {
        window.dispatch_keystroke(ks, cx);
    });
    vcx.run_until_parked();
}

fn expire_ime_guard(vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>) {
    vcx.update(|_, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, _| v.expire_composition_guard());
    });
}

fn document_line_text(vcx: &mut VisualTestContext, row: usize) -> String {
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let line = session
            .read(cx)
            .session()
            .document()
            .lines()
            .nth(row)
            .expect("line at row");
        String::from_utf8_lossy(&line.text).into_owned()
    })
}

// parity: ShellTest::tagListCompletesTagsInTheRawText
#[gpui::test]
fn tag_list_completes_tags_in_the_raw_text(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(!panel.read(cx).state().tag_list().open()));

    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.discard(cx);
            p.set_show_tags(true, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    vcx.update(|window, cx| {
        let tl = panel.read(cx).state().tag_list();
        assert!(tl.open());
        assert!(tl.popup_shown());
        assert_eq!(tl.rows().len(), 20);
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    type_str(vcx, &panel, "b");
    vcx.update(|_, cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let pop = panel.read(cx).tag_list_popup().read(cx);
        assert_eq!(pop.display_rows(i18n), vec!["be", "blur", "bord"]);
    });

    send_preedit(vcx, &panel, "e");
    vcx.update(|window, cx| {
        assert!(panel.read(cx).original_input().read(cx).is_composing());
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        assert!(panel.read(cx).state().tag_list().open());
        assert_eq!(panel.read(cx).state().tag_list().rows().len(), 3);
        assert_eq!(panel.read(cx).state().tag_list().selection(), 0);
    });

    send_commit(vcx, &panel, "l");
    vcx.update(|_, cx| {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let pop = panel.read(cx).tag_list_popup().read(cx);
        assert_eq!(pop.display_rows(i18n), vec!["blur"]);
    });

    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "enter");
    assert_eq!(line_text(vcx, &panel), "{\\blurfirst");
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 6);
        assert!(!panel.read(cx).state().tag_list().open());
        assert_eq!(panel.read(cx).state().text(), "{\\blurfirst");
    });

    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(panel.read(cx).state().tag_list().open()));
    dispatch_key(vcx, "up");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).state().tag_list().selection(), 19));
    dispatch_key(vcx, "down");
    dispatch_key(vcx, "down");
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).state().tag_list().selection(), 1);
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let pop = panel.read(cx).tag_list_popup().read(cx);
        assert_eq!(pop.selected_announcement(i18n), "\\be, Edge blur, 2 of 20");
    });
    dispatch_key(vcx, "enter");
    assert_eq!(line_text(vcx, &panel), "{\\blur\\befirst");

    type_str(vcx, &panel, "\\");
    vcx.update(|window, cx| {
        assert!(panel.read(cx).state().tag_list().open());
        panel.update(cx, |p, cx| {
            p.toggle_tag_list_option(TagListOptions::SHOW_ALL_TAGS, window, cx);
        });
        assert_eq!(
            cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .integer(ids::TEXT_EDITOR_TAG_LIST_OPTIONS, WindowId(0)),
            1
        );
        assert!(panel.read(cx).state().tag_list().open());
        assert_eq!(panel.read(cx).state().tag_list().rows().len(), 50);

        panel.update(cx, |p, cx| {
            p.toggle_tag_list_option(TagListOptions::SHOW_DESCRIPTION, window, cx);
        });
        assert_eq!(
            cx.global::<SettingsHandle>()
                .0
                .read(cx)
                .integer(ids::TEXT_EDITOR_TAG_LIST_OPTIONS, WindowId(0)),
            5
        );
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let rows = panel.read(cx).tag_list_popup().read(cx).display_rows(i18n);
        assert_eq!(rows[0], "1a - Transparency of primary colour");
        assert_eq!(TagListPopup::more_options_label(i18n), "More options");

        panel.update(cx, |p, cx| p.hover_tag_list_row(2, cx));
        assert_eq!(panel.read(cx).state().tag_list().selection(), 0);
        panel.update(cx, |p, cx| p.hover_tag_list_row(2, cx));
        assert_eq!(panel.read(cx).state().tag_list().selection(), 2);
        panel.update(cx, |p, cx| p.click_tag_list_row(2, window, cx));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\blur\\be\\3afirst");

    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(panel.read(cx).state().tag_list().open()));
    dispatch_key(vcx, "escape");
    vcx.update(|_, cx| {
        assert!(!panel.read(cx).state().tag_list().open());
        assert_eq!(panel.read(cx).state().text(), "{\\blur\\be\\3a\\first");
    });

    type_str(vcx, &panel, "f");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).state().tag_list().open());
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let rows = panel.read(cx).tag_list_popup().read(cx).display_rows(i18n);
        assert_eq!(rows[0], "fad - Fading in / fading out of text");
    });
    dispatch_key(vcx, "left");
    vcx.update(|_, cx| assert!(!panel.read(cx).state().tag_list().open()));
    dispatch_key(vcx, "right");
    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(panel.read(cx).state().tag_list().open()));
    dispatch_key(vcx, "menu");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).tag_list_popup().read(cx).options_open());
        assert!(panel.read(cx).state().tag_list().open());
    });
    dispatch_key(vcx, "escape");
    vcx.update(|window, cx| {
        assert!(!panel.read(cx).tag_list_popup().read(cx).options_open());
        assert!(panel.read(cx).state().tag_list().open());
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        panel.update(cx, |p, cx| p.on_editor_focus_lost(cx));
        assert!(!panel.read(cx).state().tag_list().open());
    });
}

// parity: ShellTest::tabWalksTheStopsOfAChosenSnippet
#[gpui::test]
fn tab_walks_the_stops_of_a_chosen_snippet(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.set_show_tags(true, cx);
            p.set_plugin_snippets(vec![PluginSnippet {
                plugin_id: "com.example.kit".to_owned(),
                plugin_name: "Kit".to_owned(),
                title: "Glow".to_owned(),
                prefix: "\\bglow".to_owned(),
                insert: "\\blur${1:3}\\bord${2:2}".to_owned(),
                description: String::new(),
            }]);
        });
    });
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    let choose = |vcx: &mut VisualTestContext, panel: &Entity<EditorPanel>| {
        focus_and_place(vcx, panel, 0);
        for ch in ["{", "\\", "b", "g"] {
            type_str(vcx, panel, ch);
        }
        vcx.update(|_, cx| {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let rows = panel.read(cx).tag_list_popup().read(cx).display_rows(i18n);
            assert_eq!(rows, vec!["Glow"]);
        });
        dispatch_key(vcx, "enter");
        assert_eq!(line_text(vcx, panel), "{\\blur3\\bord2first");
    };

    choose(vcx, &panel);
    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "3"
        );
    });
    type_str(vcx, &panel, "5");
    assert_eq!(line_text(vcx, &panel), "{\\blur5\\bord2first");

    dispatch_key(vcx, "tab");
    vcx.update(|window, cx| {
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "2"
        );
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    dispatch_key(vcx, "shift-tab");
    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "5"
        );
    });

    dispatch_key(vcx, "tab");
    dispatch_key(vcx, "tab");
    vcx.update(|window, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).selected_text(), "");
        assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 13);
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    dispatch_key(vcx, "tab");
    vcx.update(|window, cx| {
        assert!(
            !panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    vcx.update(|_, cx| panel.update(cx, |p, cx| p.discard(cx)));
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "first");

    choose(vcx, &panel);
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "{\\blur3\\bord2first");
    vcx.update(|window, cx| {
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "first");

    choose(vcx, &panel);
    let end_utf8 = line_text(vcx, &panel).len();
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(end_utf8, 1, false, window, cx);
        });
    });
    vcx.run_until_parked();
    dispatch_key(vcx, "tab");
    vcx.update(|window, cx| {
        assert!(
            !panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
}

// parity: ShellTest::anEnterThatEndsACompositionOnlyEndsIt
#[gpui::test]
fn an_enter_that_ends_a_composition_only_ends_it(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();
    let (id0, id1) = vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let lines: Vec<_> = session
            .read(cx)
            .session()
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        (lines[0], lines[1])
    });

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(panel.read(cx).state().tag_list().open()));

    send_preedit(vcx, &panel, "ㅎ");
    send_preedit(vcx, &panel, "하");
    send_preedit(vcx, &panel, "한");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).original_input().read(cx).is_composing());
        assert!(panel.read(cx).state().tag_list().open());
    });
    send_commit(vcx, &panel, "한");
    dispatch_key(vcx, "enter");
    assert_eq!(line_text(vcx, &panel), "{\\한first");
    assert_eq!(document_line_text(vcx, 0), "first");
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        assert_eq!(session.read(cx).selection().active, Some(id0));
        assert!(!panel.read(cx).state().tag_list().open());
    });

    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "enter");
    assert_eq!(line_text(vcx, &panel), "second");
    assert_eq!(document_line_text(vcx, 0), "{\\한first");
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        assert_eq!(session.read(cx).selection().active, Some(id1));
    });

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    send_preedit(vcx, &panel, "한");
    send_preedit(vcx, &panel, "");
    send_commit(vcx, &panel, "한");
    dispatch_key(vcx, "enter");
    assert_eq!(line_text(vcx, &panel), "{\\한second");
    assert_eq!(document_line_text(vcx, 1), "second");
    vcx.update(|_, cx| assert!(!panel.read(cx).state().tag_list().open()));

    expire_ime_guard(vcx, &panel);
    send_preedit(vcx, &panel, "글");
    dispatch_key(vcx, "enter");
    assert_eq!(document_line_text(vcx, 1), "second");
    assert!(!line_text(vcx, &panel).contains('\n'));
    send_commit(vcx, &panel, "글");
    assert_eq!(line_text(vcx, &panel), "{\\한글second");

    expire_ime_guard(vcx, &panel);
    send_preedit(vcx, &panel, "かんじ");
    send_preedit(vcx, &panel, "感じ");
    send_commit(vcx, &panel, "感じ");
    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "enter");
    assert_eq!(document_line_text(vcx, 1), "{\\한글感じsecond");

    expire_ime_guard(vcx, &panel);
    type_str(vcx, &panel, "x");
    assert_eq!(line_text(vcx, &panel), "x");
    dispatch_key(vcx, "enter");
    assert_eq!(document_line_text(vcx, 2), "x");
}

// parity: ShellTest::anEscapeThatEndsACompositionKeepsTheDraft
#[gpui::test]
fn an_escape_that_ends_a_composition_keeps_the_draft(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(true, cx)));

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    vcx.update(|_, cx| assert!(panel.read(cx).state().tag_list().open()));
    send_preedit(vcx, &panel, "한");
    dispatch_key(vcx, "escape");
    vcx.update(|_, cx| assert!(!panel.read(cx).state().tag_list().open()));
    assert!(line_text(vcx, &panel).starts_with("{\\"));
    send_preedit(vcx, &panel, "");
    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "first");

    focus_and_place(vcx, &panel, 0);
    type_str(vcx, &panel, "{");
    type_str(vcx, &panel, "\\");
    send_preedit(vcx, &panel, "한");
    send_preedit(vcx, &panel, "");
    send_commit(vcx, &panel, "한");
    dispatch_key(vcx, "escape");
    vcx.update(|_, cx| assert!(!panel.read(cx).state().tag_list().open()));
    assert_eq!(line_text(vcx, &panel), "{\\한first");
    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "first");

    focus_and_place(vcx, &panel, 5);
    type_str(vcx, &panel, "1");
    type_str(vcx, &panel, "2");
    assert_eq!(line_text(vcx, &panel), "first12");
    send_preedit(vcx, &panel, "한");
    send_commit(vcx, &panel, "한");
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "first12한");
    expire_ime_guard(vcx, &panel);
    dispatch_key(vcx, "escape");
    assert_eq!(line_text(vcx, &panel), "first");
}

// parity: ShellTest::boldWrapsTheSelectionWithTagsHidden
#[gpui::test]
fn bold_wraps_the_selection_with_tags_hidden(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(false, cx)));
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(0, 5, Some(window), cx);
        });
        assert!(panel.update(cx, |p, cx| p.toggle_format_tag('b', Some(window), cx)));
    });
    vcx.run_until_parked();

    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let draft = session
            .read(cx)
            .session()
            .draft_text()
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        assert_eq!(draft, "{\\b1}first{\\b0}");
        assert_eq!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .selected_range_utf16(),
            0..5
        );
    });

    dispatch_key(vcx, "ctrl-z");
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        assert!(session.read(cx).session().draft_line().is_none());
    });
}

// parity: ShellTest::undoAndRedoPlaceTheCaretAtTheChange
#[gpui::test]
fn undo_and_redo_place_the_caret_at_the_change(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    focus_and_place(vcx, &panel, 2);
    type_str(vcx, &panel, "X");
    assert_eq!(line_text(vcx, &panel), "fiXrst");

    focus_and_place(vcx, &panel, 6);
    dispatch_key(vcx, "ctrl-z");
    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 2));

    dispatch_key(vcx, "ctrl-y");
    assert_eq!(line_text(vcx, &panel), "fiXrst");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 3));

    dispatch_key(vcx, "ctrl-enter");
    focus_and_place(vcx, &panel, 0);
    dispatch_key(vcx, "ctrl-z");
    assert_eq!(line_text(vcx, &panel), "first");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 2));

    dispatch_key(vcx, "ctrl-y");
    assert_eq!(line_text(vcx, &panel), "fiXrst");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 3));
}

// parity: ShellTest::tagButtonsInsertTheirTags
#[gpui::test]
fn tag_buttons_insert_their_tags(cx: &mut TestAppContext) {
    let script = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,abc
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,def
";
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, script, 0);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.set_show_tags(true, cx);
            assert!(
                p.add_tag_button(
                    "Blur".to_owned(),
                    "\\blur3".to_owned(),
                    TagButtonType::AtCaret,
                    "tag".to_owned(),
                    cx,
                )
                .is_ok()
            );
            assert!(
                p.add_tag_button(
                    "Note".to_owned(),
                    "{note}".to_owned(),
                    TagButtonType::PlainText,
                    "tag".to_owned(),
                    cx,
                )
                .is_ok()
            );
            assert_eq!(
                p.tag_buttons().button(0).map(|b| b.name.as_str()),
                Some("Blur")
            );
        });
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.focus(window, cx);
            v.select_utf16(0, 3, Some(window), cx);
        });
        assert!(panel.update(cx, |p, cx| p.trigger_tag_button(0, Some(window), cx)));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "{\\blur3}abc{\\blur0}");

    let steps_before = vcx.update(|_, cx| {
        assert!(panel.update(cx, |p, cx| p.commit(false, cx)));
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let ids: Vec<_> = session
            .read(cx)
            .session()
            .document()
            .lines()
            .map(|l| l.id)
            .collect();
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        session.update(cx, |s, cx| {
            s.set_selection(
                Selection {
                    active: Some(ids[0]),
                    selected,
                    anchor: Some(ids[0]),
                    extent: Some(ids[1]),
                },
                cx,
            );
        });
        session.read(cx).session().history_size()
    });
    vcx.run_until_parked();

    focus_and_place(vcx, &panel, 0);
    vcx.update(|window, cx| {
        assert!(panel.update(cx, |p, cx| p.trigger_tag_button(1, Some(window), cx)));
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let s = session.read(cx).session();
        assert_eq!(s.history_size(), steps_before + 1);
        assert_eq!(
            s.history_steps().last().map(|step| step.name.as_slice()),
            Some(b"Editing multiple lines".as_slice())
        );
        let second = s.document().lines().nth(1).expect("second line");
        assert_eq!(std::str::from_utf8(&second.text).unwrap_or(""), "{note}def");
    });
}

// parity: ShellTest::lineEditorMenusKeepTheirShapeAndTheGridsNames
#[gpui::test]
fn line_editor_menus_keep_their_shape_and_the_grids_names(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.set_read_only(true, cx));
        panel.update(cx, |p, cx| {
            p.open_context_menu_for(EditorTextRole::Original, 0, false, cx);
        });
        let menu = panel.read(cx).context_menu();
        assert!(menu.open);
        assert!(menu.text_rows_separator_visible);
        assert_eq!(menu.spelling_toggle_label, "Check spelling as you type");
        panel.update(cx, |p, cx| p.close_context_menu(cx));
        assert!(!panel.read(cx).context_menu().open);

        let i18n = cx.global::<I18nHandle>().0.read(cx);
        assert_eq!(tag_strip_more_label(i18n), "More options");
        assert_eq!(add_tag_button_label(i18n), "Add a tag button…");
        assert_eq!(folded_alignment_label(i18n, 8), "Top centre (\\an8)");
        assert_eq!(folded_alignment_label(i18n, 5), "Middle centre (\\an5)");
        assert_eq!(GRID_ALIGN_DISTRIBUTE_ICON_ROLE, "align-distribute");
        assert_eq!(PHANTOM_KEEP_START_ICON_ROLE, "phantom-keep-start");
        assert_eq!(PHANTOM_KEEP_END_ICON_ROLE, "phantom-keep-end");
    });
}

// parity: ShellTest::menuKeyOpensTheFocusedItemsMenu
#[gpui::test]
fn menu_key_opens_the_focused_items_menu(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    focus_and_place(vcx, &panel, 0);
    dispatch_key(vcx, "menu");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).context_menu().open);
        panel.update(cx, |p, cx| p.close_context_menu(cx));
        assert!(!panel.read(cx).context_menu().open);
    });

    dispatch_key(vcx, "shift-f10");
    vcx.update(|_, cx| {
        assert!(panel.read(cx).context_menu().open);
        panel.update(cx, |p, cx| p.close_context_menu(cx));
    });
}

// parity: ShellTest::textMenuRowsActOnTheirField
#[gpui::test]
fn text_menu_rows_act_on_their_field(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, EPISODE_ASS, 0);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.focus(window, cx);
            v.select_all_text(window, cx);
            v.replace_text_in_range(None, "abc", window, cx);
            v.select_all_text(window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.open_context_menu_for(EditorTextRole::Original, 0, false, cx);
        });
        {
            let menu = panel.read(cx).context_menu();
            assert!(menu.row("textCut").is_some_and(|r| r.enabled));
            assert!(menu.row("textCopy").is_some_and(|r| r.enabled));
            assert!(menu.row("textDelete").is_some_and(|r| r.enabled));
            assert!(menu.row("textSelectAll").is_some_and(|r| r.enabled));
            assert!(!menu.row("textCopy").expect("copy row").shortcut.is_empty());
        }
        panel.update(cx, |p, cx| {
            p.trigger_text_menu_action(TextMenuAction::Copy, window, cx)
        });
        assert_eq!(
            cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
            Some("abc")
        );
        panel.update(cx, |p, cx| {
            p.trigger_text_menu_action(TextMenuAction::Delete, window, cx)
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "");

    vcx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.open_context_menu_for(EditorTextRole::Original, 0, false, cx);
        });
        assert!(
            panel
                .read(cx)
                .context_menu()
                .row("textUndo")
                .is_some_and(|r| r.enabled)
        );
        panel.update(cx, |p, cx| {
            p.trigger_text_menu_action(TextMenuAction::Undo, window, cx)
        });
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "abc");

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.set_read_only(true, cx);
            v.select_all_text(window, cx);
        });
        panel.update(cx, |p, cx| {
            p.open_context_menu_for(EditorTextRole::Original, 0, false, cx);
        });
        let menu = panel.read(cx).context_menu();
        assert!(!menu.row("textUndo").is_some_and(|r| r.enabled));
        assert!(!menu.row("textRedo").is_some_and(|r| r.enabled));
        assert!(!menu.row("textCut").is_some_and(|r| r.enabled));
        assert!(!menu.row("textPaste").is_some_and(|r| r.enabled));
        assert!(!menu.row("textDelete").is_some_and(|r| r.enabled));
        assert!(menu.row("textCopy").is_some_and(|r| r.enabled));
        assert!(menu.row("textSelectAll").is_some_and(|r| r.enabled));
    });
}

// parity: ShellTest::commentToggleSwitchesTheTextState
#[gpui::test]
fn comment_toggle_switches_the_text_state(cx: &mut TestAppContext) {
    let script = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold{\\b1}
Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,code once,if x then y end
";
    let (panel, vcx) = build_panel(cx, true);
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, true, cx));
        panel.update(cx, |p, cx| p.set_show_tags(true, cx));
    });
    open_script(vcx, script, 0);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().text(), "Hello wrold{\\b1}");
        assert_eq!(p.state().text_state(), TextState::Dialogue);
        assert_eq!(p.spell_marks(EditorTextRole::Original).len(), 1);
        assert_eq!(p.spell_marks(EditorTextRole::Original)[0].range, 6..11);
        assert!(
            p.state()
                .syntax_runs(EditorTextRole::Original)
                .iter()
                .any(|r| r.role == SyntaxRole::Names && r.start == 13 && r.end == 14)
        );
    });

    vcx.update(|_, cx| assert!(panel.update(cx, |p, cx| p.toggle_comment(cx))));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().text_state(), TextState::Comment);
        assert!(p.spell_marks(EditorTextRole::Original).is_empty());
        assert!(
            p.state()
                .syntax_runs(EditorTextRole::Original)
                .iter()
                .any(|r| r.role == SyntaxRole::Names && r.start == 13 && r.end == 14)
        );
    });

    vcx.update(|_, cx| assert!(panel.update(cx, |p, cx| p.set_effect("code", cx))));
    vcx.run_until_parked();
    vcx.update(|_, cx| assert_eq!(panel.read(cx).state().text_state(), TextState::Comment));

    vcx.update(|_, cx| assert!(panel.update(cx, |p, cx| p.toggle_comment(cx))));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().text_state(), TextState::Dialogue);
        assert_eq!(p.spell_marks(EditorTextRole::Original).len(), 1);
    });

    vcx.update(|_, cx| assert!(panel.update(cx, |p, cx| p.toggle_comment(cx))));
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().text_state(), TextState::Code);
        assert!(p.spell_marks(EditorTextRole::Original).is_empty());
        assert!(
            p.state()
                .syntax_runs(EditorTextRole::Original)
                .iter()
                .any(|r| r.role == SyntaxRole::TemplateVariables && r.start == 0 && r.end == 5)
        );
    });

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        let id1 = session
            .read(cx)
            .session()
            .document()
            .lines()
            .nth(1)
            .expect("second line")
            .id;
        session.update(cx, |s, cx| s.set_selection(Selection::single(id1), cx));
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let p = panel.read(cx);
        assert_eq!(p.state().text(), "if x then y end");
        assert_eq!(p.state().text_state(), TextState::Code);
        assert!(
            p.state()
                .syntax_runs(EditorTextRole::Original)
                .iter()
                .any(|r| r.role == SyntaxRole::TemplateKeywords && r.start == 0 && r.end == 2)
        );
    });
}

// parity: ShellTest::editorSpellingMenuAndDoubleClick
#[gpui::test]
fn editor_spelling_menu_and_double_click(cx: &mut TestAppContext) {
    let script = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold Teh
";
    let (panel, vcx) = build_panel(cx, true);
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, true, cx));
    });
    open_script(vcx, script, 0);
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "Hello wrold Teh");

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.handle_right_click_at_offset(7, window, cx));
    });
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let menu = panel.read(cx).context_menu();
        assert!(menu.open);
        assert_eq!(
            menu.spelling_suggestions.first().map(String::as_str),
            Some("world")
        );
        assert!(!menu.has_installed_languages_submenu);
        assert!(menu.spelling_toggle_visible);
        assert!(panel.update(cx, |p, cx| p.trigger_spelling_suggestion(0, window, cx)));
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "Hello world Teh");
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).active_session_entity().expect("active session");
        assert_eq!(
            session
                .read(cx)
                .session()
                .history_steps()
                .last()
                .map(|s| s.name.as_slice()),
            Some(b"Correcting spelling errors in the text field".as_slice())
        );
    });

    vcx.update(|window, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| {
            s.set(ids::EDITOR_SUGGESTIONS_ON_DOUBLE_CLICK, true, cx)
        });
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(13, 2, false, window, cx)
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let fix = panel.read(cx).fix_suggestions();
        assert!(fix.opened);
        assert!(fix.in_popover);
        assert_eq!(fix.rows.first().map(String::as_str), Some("The"));
        assert_eq!(panel.read(cx).original_input().read(cx).selected_text(), "");
        assert!(panel.update(cx, |p, cx| p.take_fix_suggestion(0, window, cx)));
        assert!(!panel.read(cx).fix_suggestions().opened);
    });
    vcx.run_until_parked();
    assert_eq!(line_text(vcx, &panel), "Hello world The");

    let tl_script = "\
[Script Info]
TLMode: Yes
TLMode Style: O

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,wrold
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,
";
    open_script(vcx, tl_script, 0);
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        let orig = panel.read(cx).original_input().clone();
        orig.update(cx, |v, cx| v.handle_right_click_at_offset(1, window, cx));
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert!(!panel.read(cx).context_menu().spelling_toggle_visible);
        panel.update(cx, |p, cx| p.close_context_menu(cx));
        let tl = panel.read(cx).translation_input().clone();
        tl.update(cx, |v, cx| v.handle_right_click_at_offset(0, window, cx));
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let menu = panel.read(cx).context_menu();
        assert!(menu.open);
        assert!(menu.spelling_toggle_visible);
        assert!(!menu.has_installed_languages_submenu);
    });
}

// parity: ShellTest::rightClickMovesTheCaretToThePointerOutsideTheSelection
#[gpui::test]
fn right_click_moves_the_caret_to_the_pointer_outside_the_selection(cx: &mut TestAppContext) {
    let script = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold Teh
";
    let (panel, vcx) = build_panel(cx, true);
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SPELLCHECKER, true, cx));
    });
    open_script(vcx, script, 0);
    vcx.run_until_parked();

    focus_and_place(vcx, &panel, 0);
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.handle_right_click_at_offset(8, window, cx));
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert!(panel.read(cx).context_menu().open);
        assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 8);
        assert_eq!(
            panel
                .read(cx)
                .context_menu()
                .spelling_suggestions
                .first()
                .map(String::as_str),
            Some("world")
        );
        panel.update(cx, |p, cx| p.close_context_menu(cx));
    });

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.select_utf16(0, 11, Some(window), cx);
            v.handle_right_click_at_offset(8, window, cx);
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert!(panel.read(cx).context_menu().open);
        assert_eq!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .selected_range_utf16(),
            0..11
        );
        panel.update(cx, |p, cx| p.close_context_menu(cx));
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(13, 1, false, window, cx)
        });
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 13);
        assert_eq!(panel.read(cx).original_input().read(cx).selected_text(), "");
        assert!(!panel.read(cx).context_menu().open);
    });
}

// parity: ShellTest::clickInTheLeftPaddingPutsTheCaretAtTheLineStart
#[gpui::test]
fn click_in_the_left_padding_puts_the_caret_at_the_line_start(cx: &mut TestAppContext) {
    let script = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello wrold Teh
";
    let (panel, vcx) = build_panel(cx, false);
    open_script(vcx, script, 0);
    vcx.run_until_parked();
    vcx.refresh().expect("initial frame painted");

    focus_and_place(vcx, &panel, 15);
    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(0, 1, false, window, cx)
        });
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 0);
        assert_eq!(panel.read(cx).original_input().read(cx).selected_text(), "");
    });

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(8, 2, false, window, cx)
        });
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "wrold"
        );
    });

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| {
            v.handle_left_click_at_offset(13, 3, false, window, cx)
        });
    });
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "Hello wrold Teh"
        );
        let input = panel.read(cx).original_input().clone();
        input.update(cx, |v, cx| v.handle_right_click_at_offset(8, window, cx));
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        assert!(panel.read(cx).context_menu().open);
        assert_eq!(
            panel.read(cx).original_input().read(cx).selected_text(),
            "Hello wrold Teh"
        );
    });
}

// parity: ShellTest::hardSpaceAndSoftLineBreakGoInAtTheCursor
#[gpui::test]
fn hard_space_and_soft_line_break_go_in_at_the_cursor(cx: &mut TestAppContext) {
    let script = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one two
";
    let (panel, vcx) = build_panel(cx, false);
    vcx.update(|_, cx| panel.update(cx, |p, cx| p.set_show_tags(true, cx)));
    open_script(vcx, script, 0);
    vcx.run_until_parked();

    let draft_text = |vcx: &mut VisualTestContext| -> String {
        vcx.update(|_, cx| {
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let session = ws.read(cx).active_session_entity().expect("active session");
            session
                .read(cx)
                .session()
                .draft_text()
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        })
    };

    focus_and_place(vcx, &panel, 3);
    dispatch_key(vcx, "ctrl-shift-space");
    assert_eq!(draft_text(vcx), "one\\h two");
    vcx.update(|_, cx| assert_eq!(panel.read(cx).original_input().read(cx).cursor_utf16(), 5));

    focus_and_place(vcx, &panel, 0);
    vcx.update(|window, cx| {
        assert!(panel.update(cx, |p, cx| p.insert_hard_space(Some(window), cx)));
        assert!(
            panel
                .read(cx)
                .original_input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    vcx.run_until_parked();
    assert_eq!(draft_text(vcx), "\\hone\\h two");

    focus_and_place(vcx, &panel, 8);
    dispatch_key(vcx, "shift-enter");
    assert_eq!(draft_text(vcx), "\\hone\\h\\Ntwo");

    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        let _ = settings.update(cx, |s, cx| s.set(ids::EDITOR_SOFT_LINE_BREAK, true, cx));
    });
    vcx.run_until_parked();
    focus_and_place(vcx, &panel, 0);
    dispatch_key(vcx, "shift-enter");
    assert_eq!(draft_text(vcx), "\\n\\hone\\h\\Ntwo");
}
