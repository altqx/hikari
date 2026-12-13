#![forbid(unsafe_code)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_settings::WindowId;
use hikari_subtitle::Colour;
use hikari_tools::script_properties::{
    ScriptProperties, ScriptPropertiesEdits, apply_script_properties,
};
use hikari_tools::script_resolution::Resolution;
use hikari_tools::style_manager::{ClashAction, PluginCatalog};
use hikari_tools_ui::{
    ResampleDialogView, ResolutionMismatchPrompt, ScriptPropertiesDialogView, StyleColourSlot,
    StyleManagerView,
};

const K_STYLED: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,a
";

// parity: LineEditorOptionsTest::styleManagerKeepsTheLastCatalog
#[gpui::test]
fn style_manager_keeps_the_last_catalog(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-last-cat");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            assert!(m.create_catalog("Kept", cx));
            assert_eq!(m.catalog_name(), "Kept");
            assert!(m.save_catalog(cx));
            assert!(m.choose_catalog_in("Default", "mine", false, cx));
            assert_eq!(m.catalog_name(), "Default");
        });
        assert_eq!(
            env.settings
                .read(cx)
                .text("styles.lastCatalog", WindowId(0)),
            "Kept"
        );

        let restarted = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        assert_eq!(restarted.read(cx).catalog_name(), "Kept");

        restarted.update(cx, |m, cx| {
            assert!(m.delete_catalog("Kept", "mine", cx));
        });
        let restarted_again = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        assert_eq!(restarted_again.read(cx).catalog_name(), "Default");
    });
}

// parity: LineEditorOptionsTest::aPluginsCatalogueShowsReadOnlyAndCopiesIntoMine
#[gpui::test]
fn a_plugins_catalogue_shows_read_only_and_copies_into_mine(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-plugin-cat");
    let cat_dir = dir.join("styles");
    let kit_dir = dir.join("kit");
    fs::create_dir_all(&kit_dir).expect("kit dir");
    let pack = kit_dir.join("signs.sty");
    fs::write(
        &pack,
        "Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n",
    )
    .expect("write plugin catalog");

    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.set_plugin_catalogs(
                vec![PluginCatalog {
                    name: b"Signs (Kit)".to_vec(),
                    file: pack.clone(),
                }],
                cx,
            );
            let rows = m.catalog_rows();
            let last = rows.last().expect("plugin row");
            assert_eq!(last.name, "Signs (Kit)");
            assert_eq!(last.tier, "plugin");

            assert!(m.choose_catalog_in("Signs (Kit)", "plugin", true, cx));
            assert_eq!(m.catalog_tier(), "plugin");
            assert!(m.catalog_read_only());
            assert!(m.catalog_from_plugin());
            assert_eq!(m.store_styles(), vec!["Sign"]);
            assert!(!m.delete_catalog_enabled());
            assert!(!m.store_commands_enabled());
            assert!(!m.delete_catalog("Signs (Kit)", "plugin", cx));

            let copied = m.copy_plugin_catalog_to_mine(cx).expect("copied");
            assert_eq!(copied, "Signs (Kit)");
            assert_eq!(m.catalog_tier(), "mine");
            assert_eq!(m.catalog_name(), "Signs (Kit)");
            assert!(!m.catalog_read_only());
            assert!(!m.catalog_from_plugin());
            assert_eq!(m.store_styles(), vec!["Sign"]);
            assert!(m.delete_catalog("Signs (Kit)", "mine", cx));
        });
    });
}

// parity: LineEditorOptionsTest::editStyleOffersToCreateAMissingStyle
#[gpui::test]
fn edit_style_offers_to_create_a_missing_style(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-missing");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "missing.ass", K_STYLED, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        assert_eq!(
            mgr.read(cx).document_styles_list(cx),
            vec!["Default", "Sign"]
        );

        mgr.update(cx, |m, cx| {
            assert!(!m.edit_document_style_by_name("Karaoke", cx));
            let prompt = m.missing_style_prompt().expect("missing prompt");
            assert_eq!(prompt.text, "This file has no style named “Karaoke”.");
            assert!(!m.answer_missing_style_prompt("cancel", cx));
            assert_eq!(m.document_styles_list(cx).len(), 2);

            assert!(m.edit_document_style_by_name("Sign", cx));
            assert_eq!(m.doc_selected(), &[1]);
            assert!(!m.edit_document_style_by_name("Karaoke", cx));
            assert!(!m.answer_missing_style_prompt("cancel", cx));
            assert_eq!(m.doc_selected(), &[1]);
            assert_eq!(m.editor().draft.name, b"Sign");
        });

        let steps_before = session_entity.read(cx).history_steps().len();
        mgr.update(cx, |m, cx| {
            assert!(!m.edit_document_style_by_name("Karaoke", cx));
            assert!(m.answer_missing_style_prompt("create", cx));
            assert_eq!(
                m.document_styles_list(cx),
                vec!["Default", "Sign", "Karaoke"]
            );
            assert!(m.editor().active);
            assert_eq!(m.doc_selected(), &[2]);
            assert_eq!(m.editor().draft.name, b"Karaoke");
            assert!(m.editor().name_focused);
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
    });
}

// parity: ShellTest::scriptPropertiesDialogWritesTheChangedFields
#[gpui::test]
fn script_properties_dialog_writes_the_changed_fields(cx: &mut TestAppContext) {
    let dir = temp_dir("props-changed");
    let ass = "\
[Script Info]
Title: Show
PlayResX: 640
PlayResY: 360

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
    let (workspace, session_entity, dialog, resample, doc1, doc2, ours_before) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc1, _) = open_ass_in_workspace(&env.workspace, &dir, "props.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let dialog = cx.new(|cx| {
            ScriptPropertiesDialogView::new(env.workspace.clone(), env.settings.clone(), cx)
        });
        let resample = cx.new(|cx| ResampleDialogView::new(env.workspace.clone(), cx));

        let steps_before = session_entity.read(cx).history_steps().len();
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.title_text(), "Show");
            assert_eq!(d.values().play_res_x, 640);
            d.set_translator("Someone", cx);
            d.set_play_res_x(1280, cx);
            assert!(d.accept(cx));
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Changing the subtitle header"
        );
        {
            let doc = session_entity.read(cx).document();
            assert_eq!(
                doc.script_info(b"Original Translation"),
                Some(b"Someone".as_slice())
            );
            assert_eq!(doc.script_info(b"PlayResX"), Some(b"1280".as_slice()));
            assert_eq!(doc.script_info(b"PlayResY"), Some(b"360".as_slice()));
            assert_eq!(doc.script_info(b"Title"), Some(b"Show".as_slice()));
        }

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.set_play_res_y(720, cx);
            assert!(d.accept(cx));
            assert!(!d.is_visible());
        });
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResY"),
            Some(b"720".as_slice())
        );

        dialog.update(cx, |d, cx| assert!(d.open_for_active_document(cx)));
        session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let props = ScriptProperties {
                    title: b"Show".to_vec(),
                    play_res_x: 1280,
                    play_res_y: 720,
                    wrap_style: 2,
                    reverse_collisions: true,
                    ..ScriptProperties::default()
                };
                let _ = apply_script_properties(
                    session,
                    &props,
                    ScriptPropertiesEdits::default(),
                    false,
                );
            });
        });
        dialog.update(cx, |d, cx| {
            d.set_title("Renamed", cx);
            assert!(d.accept(cx));
        });
        {
            let doc = session_entity.read(cx).document();
            assert_eq!(doc.script_info(b"Title"), Some(b"Renamed".as_slice()));
            assert_eq!(doc.script_info(b"WrapStyle"), Some(b"2".as_slice()));
            assert_eq!(doc.script_info(b"Collisions"), Some(b"Reverse".as_slice()));
        }
        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(
            session_entity.read(cx).document().script_info(b"Title"),
            Some(b"Show".as_slice())
        );

        let doc2 = env.workspace.update(cx, |ws, cx| ws.create_new(cx));
        env.workspace.update(cx, |ws, cx| {
            assert!(ws.set_active(doc1, cx));
        });
        let ours_before = session_entity.read(cx).history_steps().len();
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.set_title("Elsewhere", cx);
        });
        env.workspace.update(cx, |ws, cx| {
            assert!(ws.set_active(doc2, cx));
        });
        (
            env.workspace,
            session_entity,
            dialog,
            resample,
            doc1,
            doc2,
            ours_before,
        )
    });
    cx.update(|cx| {
        assert!(!dialog.read(cx).is_visible());
        assert_eq!(workspace.read(cx).active_document(), Some(doc2));

        resample.update(cx, |r, cx| assert!(r.open(cx)));
        assert!(resample.read(cx).is_visible());
        workspace.update(cx, |ws, cx| {
            assert!(ws.set_active(doc1, cx));
        });
    });
    cx.update(|cx| {
        assert!(!resample.read(cx).is_visible());
        assert_eq!(session_entity.read(cx).history_steps().len(), ours_before);
        assert_eq!(
            session_entity.read(cx).document().script_info(b"Title"),
            Some(b"Show".as_slice())
        );
    });
}

// parity: ShellTest::scriptPropertiesGiveTheFileItsOwnReadingLimits
#[gpui::test]
fn script_properties_give_the_file_its_own_reading_limits(cx: &mut TestAppContext) {
    let dir = temp_dir("props-limits");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,much too fast here
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "limits.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let dialog = cx.new(|cx| {
            ScriptPropertiesDialogView::new(env.workspace.clone(), env.settings.clone(), cx)
        });
        let steps_before = session_entity.read(cx).history_steps().len();
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert!(d.use_my_limits());
            assert!(!d.limits_enabled());
            assert_eq!(d.limits_draft().cps_warning, 15);
            d.toggle_use_my_limits(cx);
            assert!(d.limits_enabled());
            d.set_cps_warning(12, cx);
            assert!(d.accept(cx));
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        {
            let doc = session_entity.read(cx).document();
            assert_eq!(
                doc.script_info(b"Hikari CPS Warning"),
                Some(b"12".as_slice())
            );
            assert_eq!(doc.script_info(b"Hikari CPS Error"), Some(b"30".as_slice()));
            assert_eq!(
                doc.script_info(b"Hikari Line Length"),
                Some(b"43".as_slice())
            );
            assert_eq!(doc.script_info(b"Hikari Max Lines"), Some(b"2".as_slice()));
        }

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert!(!d.use_my_limits());
            assert_eq!(d.limits_draft().cps_warning, 12);
            d.toggle_use_my_limits(cx);
            assert!(d.accept(cx));
        });
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 2
        );
        assert!(
            session_entity
                .read(cx)
                .document()
                .script_info(b"Hikari CPS Warning")
                .is_none()
        );
    });
}

// parity: ShellTest::scriptPropertiesMoreHoldsSynchPointAndUpdateDetails
#[gpui::test]
fn script_properties_more_holds_synch_point_and_update_details(cx: &mut TestAppContext) {
    let dir = temp_dir("props-more");
    let ass = "\
[Script Info]
Title: Show
PlayResX: 640
PlayResY: 360
Synch Point: Opening song

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "synched.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let dialog = cx.new(|cx| {
            ScriptPropertiesDialogView::new(env.workspace.clone(), env.settings.clone(), cx)
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert!(d.more_expanded());
            assert_eq!(d.synch_point_text(), "Opening song");
            d.set_update_details("Fixed the signs", cx);
            assert!(d.accept(cx));
        });
        {
            let doc = session_entity.read(cx).document();
            assert_eq!(
                doc.script_info(b"Update Details"),
                Some(b"Fixed the signs".as_slice())
            );
            assert_eq!(
                doc.script_info(b"Synch Point"),
                Some(b"Opening song".as_slice())
            );
        }

        session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let props = ScriptProperties {
                    title: b"Show".to_vec(),
                    ..ScriptProperties::default()
                };
                let edits = ScriptPropertiesEdits {
                    synch_point: true,
                    update_details: true,
                    ..ScriptPropertiesEdits::default()
                };
                let _ = apply_script_properties(session, &props, edits, false);
            });
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert!(!d.more_expanded());
            d.reject(cx);
            assert!(!d.is_visible());
        });
    });
}

// parity: ShellTest::styleManagerEditsStylesAndTheCatalog
#[gpui::test]
fn style_manager_edits_styles_and_the_catalog(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-edit");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "styles.ass", K_STYLED, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            assert_eq!(m.document_styles_list(cx), vec!["Default", "Sign"]);
            let mut vals = m.begin_edit(false, 1, cx).expect("edit Sign");
            vals.name = b"Title".to_vec();
            vals.fontsize = b"36".to_vec();
            assert!(m.needs_rename_question(&vals));
            assert!(m.commit_edit(vals, vec![1], true, cx).is_ok());
        });
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Style editing"
        );
        assert_eq!(
            session_entity
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .style,
            b"Title"
        );

        mgr.update(cx, |m, cx| {
            let mut fresh = m.begin_new(false, cx);
            assert_eq!(fresh.name, b"New Style");
            fresh.name = b"Default".to_vec();
            let err = m.commit_edit(fresh, vec![], false, cx).unwrap_err();
            assert_eq!(err, "Style named “Default” already exists.");
            m.end_edit(cx);

            assert!(m.create_catalog("Show", cx));
            assert!(m.transfer_clashes(true, &[1], cx).is_empty());
            assert_eq!(m.add_to_store(&[1], &BTreeMap::new(), cx), vec![0]);
            assert_eq!(m.store_styles(), vec!["Title"]);

            let (_, report) = m.delete_unused_styles(cx).expect("clean");
            assert!(report.contains("Styles deleted:\nDefault"));
            assert_eq!(m.document_styles_list(cx), vec!["Title"]);

            let clashes = m.transfer_clashes(false, &[0], cx);
            assert_eq!(clashes.len(), 1);
            assert_eq!(clashes[0].name, "Title");
            assert!(clashes[0].same);
            assert_eq!(clashes[0].suggestion, "Title (2)");
            assert_eq!(clashes[0].occurrence, 0);

            let mut skip_choices = BTreeMap::new();
            skip_choices.insert(
                (b"Title".to_vec(), 0),
                StyleManagerView::clash_choice(ClashAction::Skip, ""),
            );
            m.add_to_document(&[0], &skip_choices, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Title"]);

            let mut rename_choices = BTreeMap::new();
            rename_choices.insert(
                (b"Title".to_vec(), 0),
                StyleManagerView::clash_choice(ClashAction::Rename, "Title (2)"),
            );
            m.add_to_document(&[0], &rename_choices, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Title", "Title (2)"]);
        });
    });
}

// parity: ShellTest::styleEditorFontBoxFiltersAsYouType
#[gpui::test]
fn style_editor_font_box_filters_as_you_type(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-font-filter");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "fonts.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.begin_edit(false, 0, cx);
            assert_eq!(
                m.editor().filtered_fonts(),
                vec!["Arial", "Comic Sans MS", "Impact", "Tahoma", "Verdana"]
            );
            m.set_font_filter("com", cx);
            assert_eq!(m.editor().filtered_fonts(), vec!["Comic Sans MS"]);
            m.set_font_filter("a", cx);
            assert_eq!(
                m.editor().filtered_fonts(),
                vec!["Arial", "Comic Sans MS", "Impact", "Tahoma", "Verdana"]
            );
            m.set_font_filter("", cx);
            assert_eq!(m.editor().filtered_fonts().len(), 5);
        });
    });
}

// parity: ShellTest::styleEditorShowsEveryBorderStyleAndEncodingMinusOne
#[gpui::test]
fn style_editor_shows_every_border_style_and_encoding_minus_one(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-border-enc");
    let cat_dir = dir.join("styles");
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Tahoma,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,4,2,2,2,10,10,10,-1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "border.ass", ass, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            let vals = m.begin_edit(false, 0, cx).expect("edit");
            assert_eq!(vals.border_style, 4);
            assert_eq!(m.editor().border_style_index(), 2);
            assert_eq!(m.border_style_label(cx), "Opaque box per line (libass)");
            assert_eq!(m.editor().encoding_index(), 0);
            assert_eq!(m.editor().encoding_code(), "-1");

            m.editor_mut().set_border_style_index(1);
            assert_eq!(m.editor().draft.border_style, 3);
            m.editor_mut().set_border_style_index(0);
            assert_eq!(m.editor().draft.border_style, 1);
        });
    });
}

// parity: ShellTest::styleEditorColoursUseThePopover
#[gpui::test]
fn style_editor_colours_use_the_popover(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-colour");
    let cat_dir = dir.join("styles");
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H40302010,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "colours.ass", ass, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.begin_edit(false, 0, cx);
            assert_eq!(
                m.editor().colour_of(StyleColourSlot::Primary),
                Colour {
                    r: 0x10,
                    g: 0x20,
                    b: 0x30,
                    a: 0x40
                }
            );
            m.open_colour_popover(StyleColourSlot::Primary, cx);
            assert!(m.editor().colour_popover.opened);
            assert_eq!(m.editor().colour_popover.slot, StyleColourSlot::Primary);
            let next = Colour {
                r: 0xAA,
                g: 0xBB,
                b: 0xCC,
                a: 0x10,
            };
            m.set_popover_colour(next, cx);
            assert_eq!(m.editor().colour_of(StyleColourSlot::Primary), next);
            m.close_colour_popover(cx);
            assert!(!m.editor().colour_popover.opened);
        });
    });
}

// parity: ShellTest::stylePopoverReopenedEndsTheOneBefore
#[gpui::test]
fn style_popover_reopened_ends_the_one_before(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-popover-reopen");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "reopen.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.begin_edit(false, 0, cx);
            m.open_colour_popover(StyleColourSlot::Primary, cx);
            let first_gen = m.editor().colour_popover.generation;
            assert!(m.editor().colour_popover.opened);
            assert_eq!(m.editor().colour_popover.slot, StyleColourSlot::Primary);

            m.open_colour_popover(StyleColourSlot::Outline, cx);
            assert!(m.editor().colour_popover.opened);
            assert_eq!(m.editor().colour_popover.slot, StyleColourSlot::Outline);
            assert!(m.editor().colour_popover.generation > first_gen);
        });
    });
}

// parity: ShellTest::styleEditorFontListFollowsTheCatalogs
#[gpui::test]
fn style_editor_font_list_follows_the_catalogs(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-font-catalogs");
    let cat_dir = dir.join("styles");
    let ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Tahoma,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-editor.ass", ass, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            assert_eq!(
                m.ass_more_menu_items(),
                vec![
                    "assMoveToTop",
                    "assMoveToBottom",
                    "assSortByName",
                    "|",
                    "assClean"
                ]
            );
            assert_eq!(
                m.store_more_menu_items(),
                vec!["storeMoveToTop", "storeMoveToBottom", "storeSortByName"]
            );
            let mut font_cats = BTreeMap::new();
            font_cats.insert(
                "A".to_owned(),
                vec!["Arial".to_owned(), "Verdana".to_owned()],
            );
            font_cats.insert("B".to_owned(), vec!["Impact".to_owned()]);
            m.set_font_catalogs(font_cats, cx);
            m.begin_edit(false, 0, cx).expect("edit");
            assert_eq!(
                m.editor().filtered_fonts(),
                vec!["Arial", "Comic Sans MS", "Impact", "Tahoma", "Verdana"]
            );
            assert_eq!(m.editor().draft.fontname, b"Tahoma");

            m.choose_font_catalog(1, cx);
            assert_eq!(m.editor().filtered_fonts(), vec!["Comic Sans MS", "Tahoma"]);
            assert_eq!(m.editor().draft.fontname, b"Tahoma");

            m.choose_font_catalog(0, cx);
            m.set_font_sample_filter(
                true,
                BTreeSet::from(["Arial".to_owned(), "Tahoma".to_owned()]),
                cx,
            );
            assert_eq!(m.editor().filtered_fonts(), vec!["Arial", "Tahoma"]);
        });
    });
}

// parity: ShellTest::styleEditorFitsTheScreen
#[gpui::test]
fn style_editor_fits_the_screen(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-fit-screen");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-fit.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.begin_edit(false, 0, cx).expect("edit");
            let wide = m.editor_layout_report(1280.0, 800.0);
            assert!(wide.window_width <= 1280.0 && wide.window_height <= 800.0);
            assert!(wide.content_width <= wide.view_width + 0.5);
            assert!(!wide.horizontal_scrollbar_visible);
            for (left, right) in wide.column_rects {
                assert!(left >= -0.5 && right <= wide.content_width + 0.5);
                assert!(right > left);
            }
            for pair in wide.column_rects.windows(2) {
                assert!(pair[0].1 <= pair[1].0 + 0.5);
            }

            let narrow = m.editor_layout_report(700.0, 600.0);
            assert!(narrow.window_width <= 700.0 && narrow.window_height <= 600.0);
            assert!(narrow.horizontal_scrollbar_visible);
            assert!(narrow.horizontal_scrollbar_size < 1.0);
        });
    });
}

// parity: ShellTest::styleEditorChoiceIsNotKeptWithinTheList
#[gpui::test]
fn style_editor_choice_is_not_kept_within_the_list(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-choice-delete");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-choice.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            let mut font_cats = BTreeMap::new();
            font_cats.insert(
                "A".to_owned(),
                vec!["Arial".to_owned(), "Verdana".to_owned()],
            );
            font_cats.insert("B".to_owned(), vec!["Impact".to_owned()]);
            m.set_font_catalogs(font_cats, cx);
            m.begin_edit(false, 0, cx).expect("edit");

            m.choose_font_catalog(3, cx);
            assert_eq!(m.editor().filtered_fonts(), vec!["Impact"]);

            assert!(m.delete_font_catalog("B", cx));
            assert_eq!(
                m.editor().font_catalog_choices(),
                vec!["All fonts", "Without catalogue", "A"]
            );
            assert_eq!(m.editor().font_catalog_index, 0);
            assert_eq!(
                m.editor().filtered_fonts(),
                vec!["Arial", "Comic Sans MS", "Impact", "Tahoma", "Verdana"]
            );

            m.choose_font_catalog(2, cx);
            assert_eq!(m.editor().current_font_catalog_label(), "A");
            assert_eq!(m.editor().filtered_fonts(), vec!["Arial", "Verdana"]);

            m.choose_font_catalog(0, cx);
            assert_eq!(m.editor().current_font_catalog_label(), "All fonts");
        });
    });
}

// parity: ShellTest::styleEditorFontListAndLiveSample
#[gpui::test]
fn style_editor_font_list_and_live_sample(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-big-fonts");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-fonts.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            m.begin_edit(false, 0, cx).expect("edit");
            let typed = m.editor().draft.fontname.clone();
            let mut big = vec![
                "Arial".to_owned(),
                "Comic Sans MS".to_owned(),
                "Impact".to_owned(),
                "Tahoma".to_owned(),
                "Verdana".to_owned(),
            ];
            while big.len() < 6000 {
                big.push(format!("Not a font {}", big.len()));
            }
            m.set_available_fonts(big, cx);
            assert_eq!(m.editor().draft.fontname, typed);

            let looked_before = m.editor().font_face_lookups;
            m.open_font_dropdown(cx);
            let shown = m.editor().visible_font_rows().len();
            assert!(shown > 0 && shown < 120);
            assert!(m.editor().font_face_lookups - looked_before < 120);
            assert_eq!(m.editor().live_sample_family, "Arial");

            m.position_font_dropdown_at_end(cx);
            assert!(!m.editor().visible_font_rows().is_empty());
            assert!(m.editor().visible_font_rows().len() < 120);
            m.position_font_dropdown_at_beginning(cx);
            assert_eq!(m.editor().visible_font_rows()[0], "Arial");
        });
    });
}

// parity: ShellTest::styleEditOpensTheStyleManagerOnTheStyle
#[gpui::test]
fn style_edit_opens_the_style_manager_on_the_style(cx: &mut TestAppContext) {
    let dir = temp_dir("styles-edit-open");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "edit.ass", K_STYLED, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        mgr.update(cx, |m, cx| {
            assert!(!m.is_visible());
            assert!(m.edit_document_style_by_name("Sign", cx));
            m.set_visible(true, cx);
            assert!(m.is_visible());
            assert_eq!(m.doc_selected(), &[1]);
            assert_eq!(m.editor().draft.name, b"Sign");
            m.set_visible(false, cx);
        });
    });
}

// parity: ShellTest::resolutionMismatchAndResample
#[gpui::test]
fn resolution_mismatch_and_resample(cx: &mut TestAppContext) {
    let dir = temp_dir("resample-mismatch");
    let ass = "\
[Script Info]
PlayResX: 100
PlayResY: 100

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(10,10)}a
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "resample.ass", ass, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");

        let video_res = Resolution {
            width: 320,
            height: 240,
        };
        let script_res = Resolution {
            width: 100,
            height: 100,
        };
        let mut prompt =
            ResolutionMismatchPrompt::for_mismatch(video_res, script_res).expect("mismatch prompt");
        assert!(prompt.visible);
        assert_eq!(prompt.title(cx), "Open video");
        assert_eq!(
            prompt.sizes_text(cx),
            "Video 320 × 240. The subtitles were laid out for 100 × 100."
        );
        assert!(prompt.dont_ask_visible);
        assert!(!prompt.set_layout_visible);
        assert_eq!(prompt.chosen, "resample");
        assert_eq!(prompt.answer_label(cx), "Resample");
        assert_eq!(
            prompt.choices(),
            vec!["resample", "keep", "stretch", "sizeOnly"]
        );
        assert!(prompt.answer("resample", &env.workspace, cx));
        assert!(!prompt.visible);
        assert_eq!(
            session_entity.read(cx).history_steps().last().unwrap().name,
            b"Changing subtitles resolution"
        );
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResX"),
            Some(b"320".as_slice())
        );

        let resample = cx.new(|cx| ResampleDialogView::new(env.workspace.clone(), cx));
        resample.update(cx, |r, cx| {
            r.set_video_resolution(Some(video_res), cx);
            assert!(r.open(cx));
            assert_eq!(r.from_resolution(), video_res);
            assert!(!r.ok_enabled());
            assert!(!r.target_from_video_enabled());
            assert!(!r.target_from_subtitles_enabled());

            r.set_target_resolution(100, 100, cx);
            assert!(r.ok_enabled());
            assert!(r.target_from_video_enabled());
            assert!(r.aspect_section_visible());
            assert!(r.apply(cx));
            assert!(!r.is_visible());
        });
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResY"),
            Some(b"100".as_slice())
        );

        resample.update(cx, |r, cx| {
            assert!(r.open(cx));
            r.set_target_resolution(200, 200, cx);
            assert!(r.apply(cx));
            assert!(!r.is_visible());
        });
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResX"),
            Some(b"200".as_slice())
        );
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResY"),
            Some(b"200".as_slice())
        );

        resample.update(cx, |r, cx| {
            assert!(r.open(cx));
            r.set_target_resolution(400, 400, cx);
        });
        session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                let props = ScriptProperties {
                    play_res_x: 300,
                    play_res_y: 300,
                    ..ScriptProperties::default()
                };
                let edits = ScriptPropertiesEdits {
                    play_res_x: true,
                    play_res_y: true,
                    ..ScriptPropertiesEdits::default()
                };
                let _ = apply_script_properties(session, &props, edits, false);
            });
        });
        let history_before = session_entity.read(cx).history_steps().len();
        resample.update(cx, |r, cx| {
            assert!(!r.apply(cx));
            assert!(r.is_visible());
            assert_eq!(
                r.from_resolution(),
                Resolution {
                    width: 300,
                    height: 300
                }
            );
            assert_eq!(
                session_entity.read(cx).history_steps().len(),
                history_before
            );
            assert!(r.apply(cx));
            assert!(!r.is_visible());
        });
        assert_eq!(
            session_entity.read(cx).document().script_info(b"PlayResX"),
            Some(b"400".as_slice())
        );
    });
}

// parity: ShellTest::settingsScriptPropertiesSetYourOwnCredits
#[gpui::test]
fn settings_script_properties_set_your_own_credits(cx: &mut TestAppContext) {
    let dir = temp_dir("props-credits-settings");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        assert!(
            !env.settings
                .read(cx)
                .boolean("scriptProperties.translationOn", WindowId(0))
        );
        env.settings.update(cx, |s, cx| {
            let _ = s.set("scriptProperties.translationOn", true, cx);
            let _ = s.set("scriptProperties.translation", "Kei", cx);
        });
        assert!(
            env.settings
                .read(cx)
                .boolean("scriptProperties.translationOn", WindowId(0))
        );
        assert_eq!(
            env.settings
                .read(cx)
                .text("scriptProperties.translation", WindowId(0)),
            "Kei"
        );
    });
}
