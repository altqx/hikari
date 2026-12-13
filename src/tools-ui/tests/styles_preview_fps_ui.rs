mod common;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use common::{open_ass_in_workspace, setup_env};
use gpui::{AppContext as _, TestAppContext};
use hikari_seams::{
    FontDiagnostic, ServiceError, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus,
    SubtitleRenderer, SubtitleSurface, Timecodes, VideoMetadata,
};
use hikari_settings::WindowId;
use hikari_subtitle::Colour;
use hikari_tools::style_manager::{ClashChoices, StyleMove, default_style, document_styles};
use hikari_tools_ui::{
    EditableComboState, PreviewFrame, PreviewRect, PreviewTarget, ResampleAspectMode,
    ResampleDialogView, STANDARD_FPS_CHOICES, SetNewFpsDialogView, StyleColourSlot,
    StyleFocusTarget, StyleManagerView, dialog_natural_bounds, format_preview_chip,
    render_style_on_frame,
};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hikari-tools-ui-p3-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

const K_STYLED_THREE: &str = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1
Style: Alpha,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,a
Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c
";

struct SyntheticStyleRenderer {
    width: u32,
    height: u32,
    alignment: u8,
    has_play_res: bool,
    has_dialogue: bool,
}

impl SyntheticStyleRenderer {
    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            alignment: 2,
            has_play_res: false,
            has_dialogue: false,
        }
    }
}

impl SubtitleRenderer for SyntheticStyleRenderer {
    fn configure(&mut self, cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
        self.width = cfg.frame_width;
        self.height = cfg.frame_height;
        Ok(())
    }

    fn add_memory_font(&mut self, _name: &str, _bytes: &[u8]) {}
    fn clear_memory_fonts(&mut self) {}

    fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
        let text = String::from_utf8_lossy(ass_bytes);
        self.has_play_res = text.contains("PlayResX:") && text.contains("PlayResY:");
        self.has_dialogue = text.lines().any(|l| l.starts_with("Dialogue:"));
        self.alignment = 2;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Style:") {
                let parts: Vec<&str> = rest.split(',').collect();
                if let Some(align) = parts.get(18).and_then(|s| s.trim().parse::<u8>().ok()) {
                    self.alignment = align;
                }
            }
        }
        Ok(())
    }

    fn render_into(
        &mut self,
        _pts_ms: i64,
        _prev_dirty: Option<SubtitleDirtyRect>,
        surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError> {
        surface.rgba8_premul.fill(0);
        if !self.has_dialogue || surface.width < 40 || surface.height < 24 {
            return Ok(SubtitleRenderStatus::Empty { cleared_rect: None });
        }
        let glyph_w = if self.has_play_res { 36 } else { 52 }.min(surface.width - 12);
        let glyph_h = if self.has_play_res { 14 } else { 20 }.min(surface.height - 12);
        let margin = 10u32;
        let x0 = match self.alignment {
            1 | 4 | 7 => margin,
            3 | 6 | 9 => surface.width.saturating_sub(glyph_w + margin),
            _ => (surface.width.saturating_sub(glyph_w)) / 2,
        };
        let y0 = match self.alignment {
            7..=9 => margin,
            4..=6 => (surface.height.saturating_sub(glyph_h)) / 2,
            _ => surface.height.saturating_sub(glyph_h + margin),
        };
        for y in y0..(y0 + glyph_h) {
            for x in x0..(x0 + glyph_w) {
                let idx = (y as usize) * surface.stride_bytes + (x as usize) * 4;
                surface.rgba8_premul[idx] = 255;
                surface.rgba8_premul[idx + 1] = 255;
                surface.rgba8_premul[idx + 2] = 255;
                surface.rgba8_premul[idx + 3] = 255;
            }
        }
        let rect = SubtitleDirtyRect {
            x: x0,
            y: y0,
            width: glyph_w,
            height: glyph_h,
        };
        Ok(SubtitleRenderStatus::Rendered {
            drawn_bounds: rect,
            upload_rect: rect,
            image_count: 1,
            cost: None,
        })
    }

    fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
}

// parity: ShellTest::styleManagerEditsInPlace
#[gpui::test]
fn style_manager_edits_in_place(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-in-place");
    let cat_dir = dir.join("styles");
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "in-place.ass", K_STYLED_THREE, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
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
            m.open_manager(cx);
            assert_eq!(m.doc_selected(), &[1]);
            assert!(m.editor().active);
            assert_eq!(m.field_display_text("name"), "Sign");
            assert!(!m.apply_enabled(cx) && !m.revert_enabled() && m.ok_enabled(cx));
            assert!(!m.reset_visible("fontsize"));

            m.edit_field("fontsize", "36", cx);
            assert!(m.is_dirty());
            assert!(m.apply_enabled(cx) && m.revert_enabled());
            assert!(m.reset_visible("fontsize"));
            assert_eq!(m.unapplied_mark_count(), 1);
            m.reset_field("fontsize", cx);
            assert_eq!(m.field_display_text("fontsize"), "20");
            assert!(!m.is_dirty());
            assert_eq!(m.unapplied_mark_count(), 0);

            m.edit_field("fontsize", "36", cx);
            m.pick(false, vec![0], cx);
            assert_eq!(
                m.prompt().map(|p| p.text.as_str()),
                Some("Apply the changes to “Sign”?")
            );
            assert!(m.answer_prompt("cancel", cx));
            assert_eq!(m.doc_selected(), &[1]);
            assert!(m.is_dirty());

            m.pick(false, vec![0], cx);
            assert!(m.answer_prompt("discard", cx));
            assert_eq!(m.doc_selected(), &[0]);
            assert_eq!(m.field_display_text("name"), "Default");
            assert_eq!(
                document_styles(session.read(cx).session()).unwrap()[1].fontsize,
                b"20"
            );

            m.pick(false, vec![1], cx);
            m.edit_field("fontsize", "36", cx);
            m.pick(false, vec![0], cx);
            assert!(m.answer_prompt("apply", cx));
            assert_eq!(
                document_styles(session.read(cx).session()).unwrap()[1].fontsize,
                b"36"
            );
            assert_eq!(m.doc_selected(), &[0]);

            m.edit_field("shadow", "7", cx);
            m.revert_edit(cx);
            assert_eq!(m.field_display_text("shadow"), "2");
            assert!(!m.is_dirty());

            m.pick(false, vec![1], cx);
            m.edit_field("name", "", cx);
            assert_eq!(m.name_problem(cx).as_deref(), Some("A style needs a name."));
            assert!(!m.ok_enabled(cx) && !m.apply_enabled(cx));

            m.edit_field("name", "Default", cx);
            assert_eq!(
                m.name_problem(cx).as_deref(),
                Some("This file already has a style named “Default”.")
            );
            assert!(!m.rename_lines_visible(cx));

            m.edit_field("name", "", cx);
            m.type_name_chars(&['T', 'i', ',', 't', 'l', 'e'], cx);
            assert_eq!(m.field_display_text("name"), "Title");
            assert!(m.name_problem(cx).is_none());
            assert!(m.rename_lines_visible(cx));
            assert_eq!(
                m.rename_lines_label(cx),
                "Rename it in the 2 lines that use it"
            );
            assert!(m.rename_lines_checked());
            m.set_rename_lines_checked(false, cx);
            assert!(m.apply_edit(cx));
            assert_eq!(
                document_styles(session.read(cx).session()).unwrap()[1].name,
                b"Title"
            );
            assert_eq!(
                session.read(cx).document().lines().next().unwrap().style,
                b"Sign"
            );
            assert!(!m.rename_lines_visible(cx));

            m.edit_field("name", "Sign", cx);
            assert!(!m.rename_lines_visible(cx));
            assert!(m.apply_edit(cx));
            m.edit_field("name", "Title", cx);
            assert!(m.rename_lines_checked());
            assert!(m.apply_edit(cx));
            assert_eq!(
                session.read(cx).document().lines().next().unwrap().style,
                b"Title"
            );
            assert_eq!(
                session.read(cx).document().lines().nth(1).unwrap().style,
                b"Title"
            );

            m.pick(false, vec![0, 1], cx);
            assert!(m.is_multi());
            assert!(!m.name_enabled());
            let mixed = m.mixed_fields();
            assert!(mixed.contains(&"alignment".to_owned()));
            assert!(mixed.contains(&"fontsize".to_owned()));
            assert_eq!(m.field_display_text("fontsize"), "");
            assert_eq!(m.field_placeholder("fontsize", cx), "Multiple values");
            assert!(m.preview_note_visible());

            m.edit_field("shadow", "5", cx);
            assert!(m.apply_edit(cx));
            let styles = document_styles(session.read(cx).session()).unwrap();
            assert_eq!(styles[0].shadow, b"5");
            assert_eq!(styles[1].shadow, b"5");
            assert_eq!(styles[0].alignment, b"2");
            assert_eq!(styles[1].alignment, b"8");
            assert_eq!(styles[0].fontsize, b"20");
            assert_eq!(styles[1].fontsize, b"36");
            assert_eq!(m.doc_selected(), &[0, 1]);

            m.edit_field("fontsize", "20", cx);
            assert!(m.apply_enabled(cx));
            assert!(m.reset_visible("fontsize"));
            m.reset_field("fontsize", cx);
            assert_eq!(m.field_display_text("fontsize"), "");
            assert!(m.mixed_fields().contains(&"fontsize".to_owned()));
            assert!(!m.is_dirty());

            m.edit_field("fontsize", "20", cx);
            assert!(m.apply_edit(cx));
            let styles = document_styles(session.read(cx).session()).unwrap();
            assert_eq!(styles[0].fontsize, b"20");
            assert_eq!(styles[1].fontsize, b"20");
            assert!(!m.mixed_fields().contains(&"fontsize".to_owned()));

            let count = m.document_styles_list(cx).len();
            m.begin_new_style(false, cx);
            assert!(m.is_pending_new());
            assert_eq!(m.field_display_text("name"), "New Style");
            assert!(m.editor().name_focused);
            assert_eq!(m.filtered_document_style_rows(cx).len(), count + 1);
            assert_eq!(m.document_styles_list(cx).len(), count);
            m.revert_edit(cx);
            assert!(!m.editor().active);
            assert_eq!(m.filtered_document_style_rows(cx).len(), count);

            m.begin_new_style(false, cx);
            m.edit_field("name", "Karaoke", cx);
            assert!(m.ok_edit(cx));
            assert!(!m.is_visible());
            assert_eq!(m.document_styles_list(cx).last().unwrap(), "Karaoke");
        });

        let geom = env
            .settings
            .read(cx)
            .list("workspace.dialogGeometry", WindowId(0));
        assert!(geom.iter().any(|entry| entry.contains("styleManager")));
    });
}

// parity: ShellTest::styleManagerListsCatalogsAndKeys
#[gpui::test]
fn style_manager_lists_catalogs_and_keys(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-lists");
    let cat_dir = dir.join("styles");
    let state = cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        let (first_id, _) = open_ass_in_workspace(
            &env.workspace,
            &dir,
            "lists.ass",
            &K_STYLED_THREE.replace("Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n", ""),
            cx,
        );
        let first_session = env.workspace.read(cx).session_entity(first_id).unwrap();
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
            m.open_manager(cx);
            assert_eq!(m.filtered_document_style_rows(cx).len(), 3);
            m.set_style_filter("si", cx);
            assert_eq!(m.filtered_document_style_rows(cx).len(), 1);
            m.set_style_filter("", cx);
            assert_eq!(m.filtered_document_style_rows(cx).len(), 3);

            assert!(m.add_to_store_enabled());
            assert!(!m.add_to_ass_enabled());
            m.pick(true, vec![0], cx);
            assert!(m.doc_selected().is_empty());
            assert!(m.is_editing_store());
            assert!(m.add_to_ass_enabled());
            assert!(!m.add_to_store_enabled());

            m.pick(false, vec![0], cx);
            m.set_focus_target(StyleFocusTarget::AssList, cx);
            m.move_selected_styles(false, StyleMove::Down, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Sign", "Default", "Alpha"]);
            assert_eq!(m.doc_selected(), &[1]);
            m.move_selection_down(cx);
            assert_eq!(m.doc_selected(), &[2]);
            m.delete_selected_styles(false, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Sign", "Default"]);
            m.set_focus_target(StyleFocusTarget::AssList, cx);
            m.press_f6(cx);
            assert_eq!(m.focus_target(), StyleFocusTarget::StyleName);
            m.press_f6(cx);
            assert_eq!(m.focus_target(), StyleFocusTarget::StoreList);
            m.press_f6(cx);
            assert_eq!(m.focus_target(), StyleFocusTarget::AssList);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            assert_eq!(m.document_styles_list(cx).len(), 3);
            assert!(m.delete_unused_with_toast(cx));
            assert_eq!(m.document_styles_list(cx), vec!["Sign"]);
            let toast = m.latest_toast().expect("toast");
            assert_eq!(toast.title, "Deleted 2 unused styles");
            assert_eq!(toast.text, "Default, Alpha\nUndo puts them back.");
            assert!(toast.details.contains("Styles deleted:\nDefault\nAlpha\n"));
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            assert_eq!(m.document_styles_list(cx).len(), 3);

            m.open_new_catalog_popover(cx);
            assert!(m.new_catalog_popover_open());
            m.set_new_catalog_name("Default", cx);
            assert!(!m.new_catalog_create_enabled());
            m.set_new_catalog_name("SY1 show", cx);
            assert!(m.confirm_new_catalog(cx));
            assert!(!m.new_catalog_popover_open());
            assert_eq!(m.catalog_name(), "SY1 show");
            assert_eq!(
                env.settings
                    .read(cx)
                    .text("styles.lastCatalog", WindowId(0)),
                "SY1 show"
            );
            m.request_delete_catalog(cx);
            let prompt = m.prompt().expect("delete prompt");
            assert_eq!(prompt.text, "Delete the catalogue “SY1 show”?");
            assert_eq!(prompt.default_button, "cancel");
            assert!(m.answer_prompt("delete", cx));
            assert!(!m.catalog_rows().iter().any(|c| c.name == "SY1 show"));

            m.pick(false, vec![0], cx);
            m.edit_field("fontsize", "44", cx);
        });

        let (second_id, _) =
            open_ass_in_workspace(&env.workspace, &dir, "lists-other.ass", K_STYLED_THREE, cx);
        let second_session = env.workspace.read(cx).session_entity(second_id).unwrap();
        let second_size_before = document_styles(second_session.read(cx).session()).unwrap()[0]
            .fontsize
            .clone();
        (
            env,
            mgr,
            first_id,
            first_session,
            second_session,
            second_size_before,
        )
    });
    let (env, mgr, first_id, first_session, second_session, second_size_before) = state;
    cx.run_until_parked();
    cx.update(|cx| {
        mgr.update(cx, |m, cx| {
            let prompt = m.prompt().expect("tab switch prompt");
            assert_eq!(prompt.detail, "You edited it in the file shown before.");
            assert!(m.answer_prompt("apply", cx));
            assert_eq!(
                document_styles(first_session.read(cx).session()).unwrap()[0].fontsize,
                b"44"
            );
            assert_eq!(m.doc_selected(), &[0]);
            assert!(!m.is_dirty());
            m.edit_field("fontsize", "55", cx);
        });

        env.workspace
            .update(cx, |ws, cx| ws.set_active(first_id, cx));
    });
    cx.run_until_parked();
    cx.update(|cx| {
        mgr.update(cx, |m, cx| {
            assert!(m.prompt().is_some());
            assert!(m.answer_prompt("discard", cx));
            assert_eq!(
                document_styles(second_session.read(cx).session()).unwrap()[0].fontsize,
                second_size_before
            );
            assert!(!m.is_dirty());
            assert_eq!(m.document_styles_list(cx), vec!["Sign", "Default", "Alpha"]);

            m.pick(false, vec![0, 1], cx);
            m.sort_list(false, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Alpha", "Default", "Sign"]);
            assert_eq!(m.doc_selected(), &[1, 2]);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            assert_eq!(m.document_styles_list(cx)[0], "Sign");
            m.end_edit(cx);
            m.set_style_filter("alp", cx);
            assert_eq!(m.filtered_document_style_rows(cx).len(), 1);
            m.pick(false, vec![2], cx);
            m.delete_selected_styles(false, cx);
            assert_eq!(m.document_styles_list(cx).len(), 2);
            assert!(m.doc_selected().is_empty());
            assert!(!m.editor().active);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.set_style_filter("", cx);
            m.pick(false, vec![1], cx);
            m.edit_field("fontsize", "61", cx);
            let cur_cat = m.catalog_name();
            m.request_choose_catalog(&cur_cat, cx);
            assert!(m.answer_prompt("discard", cx));
            assert!(m.editor().active);
            assert_eq!(m.doc_selected(), &[1]);
            assert_eq!(m.field_display_text("fontsize"), "20");

            assert!(m.create_catalog("SY1 other", cx));
            m.save_catalog(cx);
            assert!(m.create_catalog("SY1 from", cx));
            m.add_to_store(&[0], &ClashChoices::default(), cx);
            m.save_catalog(cx);
            m.pick(true, vec![0], cx);
            assert_eq!(m.field_display_text("name"), "Sign");
            m.edit_field("fontsize", "77", cx);
        });

        let cat_ass = "\
[Script Info]
ScriptType: v4.00+
Last Style Storage: SY1 other

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
";
        open_ass_in_workspace(&env.workspace, &dir, "lists-catalog.ass", cat_ass, cx);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        mgr.update(cx, |m, cx| {
            let prompt = m.prompt().expect("catalog switch prompt");
            assert_eq!(
                prompt.detail,
                "The file shown now uses the catalogue “SY1 other”."
            );
            assert!(m.answer_prompt("apply", cx));
            assert_eq!(m.catalog_name(), "SY1 other");
            assert_eq!(
                m.catalogs().find(b"SY1 from", b"Sign").unwrap().fontsize,
                b"77"
            );
            assert!(m.store_styles().is_empty());
            assert!(m.delete_catalog("SY1 other", "mine", cx));
            assert!(m.delete_catalog("SY1 from", "mine", cx));
            m.close_manager(cx);
            assert!(!m.is_visible());
        });
    });
}

// parity: ShellTest::styleManagerFollowsItsStyles
#[gpui::test]
fn style_manager_follows_its_styles(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-follows");
    let cat_dir = dir.join("styles");
    let style_of =
        |sess: &gpui::Entity<hikari_shell::DocumentSessionEntity>, name: &[u8], cx: &gpui::App| {
            document_styles(sess.read(cx).session())
                .unwrap()
                .into_iter()
                .find(|s| s.name == name)
                .unwrap()
        };
    let (env, mgr, first_session, second_id) = cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        let (first_id, _) =
            open_ass_in_workspace(&env.workspace, &dir, "follow.ass", K_STYLED_THREE, cx);
        let first_session = env.workspace.read(cx).session_entity(first_id).unwrap();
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
            m.open_manager(cx);
            m.pick(false, vec![1], cx);
            m.toggle_bold(cx);
            assert!(m.reset_visible("emphasis"));
            assert!(m.apply_edit(cx));
            assert!(style_of(&first_session, b"Sign", cx).bold);

            m.pick(false, vec![0, 1], cx);
            assert!(m.mixed_fields().contains(&"bold".to_owned()));
            assert!(!m.bold_checked());
            assert!(m.mixed_mark_visible("bold") && !m.mixed_mark_visible("italic"));
            assert!(!m.reset_visible("emphasis"));
            m.toggle_bold(cx);
            assert!(
                !m.mixed_fields().contains(&"bold".to_owned())
                    && m.resolved_fields().contains(&"bold".to_owned())
            );
            assert!(!m.mixed_mark_visible("bold"));
            assert!(m.reset_visible("emphasis"));
            m.reset_field("emphasis", cx);
            assert!(m.mixed_fields().contains(&"bold".to_owned()));
            assert!(m.resolved_fields().is_empty());
            assert!(m.mixed_mark_visible("bold"));
            assert!(!m.is_dirty());

            let mut values = document_styles(first_session.read(cx).session()).unwrap()[0].clone();
            values.primary.r = 1;
            let mut all = document_styles(first_session.read(cx).session()).unwrap();
            all[0] = values;
            let origin: Vec<Option<usize>> = (0..all.len()).map(Some).collect();
            let _ = first_session.update(cx, |s, cx| {
                s.update_session(cx, |sess| {
                    hikari_tools::style_manager::set_document_styles(
                        sess, &all, &origin, None, None,
                    )
                })
            });
            m.sync_after_document_change(cx);
            assert!(m.mixed_fields().contains(&"primary".to_owned()));
            assert_eq!(m.doc_selected(), &[0, 1]);

            m.open_colour_popover_inplace(StyleColourSlot::Primary, cx);
            assert!(m.editor().colour_popover.opened);
            m.set_popover_rgb(9, 9, 9, cx);
            assert!(m.resolved_fields().contains(&"primary".to_owned()));
            m.cancel_colour_popover(cx);
            assert!(!m.editor().colour_popover.opened);
            assert!(m.mixed_fields().contains(&"primary".to_owned()));
            assert!(!m.resolved_fields().contains(&"primary".to_owned()));
            assert!(!m.is_dirty());

            m.sort_list(false, cx);
            assert_eq!(m.document_styles_list(cx), vec!["Alpha", "Default", "Sign"]);
            assert_eq!(m.doc_selected(), &[1, 2]);
            m.edit_field("shadow", "9", cx);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(m.document_styles_list(cx), vec!["Default", "Sign", "Alpha"]);
            assert_eq!(m.doc_selected(), &[0, 1]);
            assert!(m.is_dirty());
            assert!(m.apply_edit(cx));
            assert_eq!(style_of(&first_session, b"Default", cx).shadow, b"9");
            assert_eq!(style_of(&first_session, b"Sign", cx).shadow, b"9");
            assert_eq!(style_of(&first_session, b"Alpha", cx).shadow, b"2");

            m.begin_new_style(false, cx);
            m.edit_field("name", "Gone", cx);
            assert!(m.apply_edit(cx));
            assert_eq!(m.document_styles_list(cx).len(), 4);
            m.pick(false, vec![3], cx);
            assert_eq!(m.field_display_text("name"), "Gone");
            m.edit_field("fontsize", "32", cx);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(m.document_styles_list(cx).len(), 3);
            let toast = m.latest_toast().expect("gone toast");
            assert_eq!(toast.title, "Changes to “Gone” not applied");
            assert_eq!(toast.text, "The style is gone.");
            assert!(!m.editor().active);

            m.pick(false, vec![1], cx);
            m.edit_field("fontsize", "30", cx);
            assert!(m.apply_edit(cx));
            assert_eq!(style_of(&first_session, b"Sign", cx).fontsize, b"30");
            m.edit_field("shadow", "6", cx);
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(m.field_display_text("fontsize"), "20");
            assert!(m.is_dirty());
            assert_eq!(m.field_display_text("shadow"), "6");
            assert!(m.apply_edit(cx));
            assert_eq!(style_of(&first_session, b"Sign", cx).fontsize, b"20");
            assert_eq!(style_of(&first_session, b"Sign", cx).shadow, b"6");

            m.pick(false, vec![0], cx);
            m.edit_field("spacing", "3", cx);
            assert!(m.apply_edit(cx));
        });

        assert!(first_session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(style_of(&first_session, b"Default", cx).spacing, b"0");
            m.pick(false, vec![0, 1], cx);
            assert!(!m.mixed_fields().contains(&"spacing".to_owned()));
            m.edit_field("spacing", "3", cx);
        });

        assert!(first_session.update(cx, |s, cx| s.redo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(style_of(&first_session, b"Default", cx).spacing, b"3");
            assert!(m.resolved_fields().contains(&"spacing".to_owned()));
            assert!(m.is_dirty());
            assert!(m.apply_edit(cx));
            assert_eq!(style_of(&first_session, b"Default", cx).spacing, b"3");
            assert_eq!(style_of(&first_session, b"Sign", cx).spacing, b"3");

            m.pick(false, vec![1], cx);
            m.edit_field("name", "Default", cx);
            m.edit_field("fontsize", "41", cx);
        });

        let (second_id, _) =
            open_ass_in_workspace(&env.workspace, &dir, "follow-other.ass", K_STYLED_THREE, cx);
        (env, mgr, first_session, second_id)
    });
    cx.run_until_parked();
    cx.update(|cx| {
        mgr.update(cx, |m, cx| {
            assert!(m.prompt().is_some());
            assert!(m.editor().active && m.is_dirty());
            assert_eq!(m.doc_selected(), &[1]);
            assert!(m.answer_prompt("apply", cx));
            assert_eq!(style_of(&first_session, b"Sign", cx).fontsize, b"41");
            assert_eq!(style_of(&first_session, b"Default", cx).fontsize, b"20");
            let toast = m.latest_toast().expect("not renamed toast");
            assert_eq!(toast.title, "Style not renamed");
            assert!(toast.text.starts_with("“Sign” keeps its name;"));

            assert_eq!(m.doc_selected(), &[0]);
            m.edit_field("fontsize", "50", cx);
        });

        env.workspace.update(cx, |ws, cx| {
            ws.close(second_id, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|cx| {
        mgr.update(cx, |m, cx| {
            let toast = m.latest_toast().expect("closed toast");
            assert_eq!(toast.text, "Its file was closed.");
            assert!(m.prompt().is_none());
            assert!(!m.is_dirty());

            assert!(m.create_catalog("SY1 b", cx));
            m.add_to_store(&[1], &ClashChoices::default(), cx);
            m.save_catalog(cx);
            assert!(m.create_catalog("SY1 a", cx));
            m.add_to_store(&[1], &ClashChoices::default(), cx);
            m.save_catalog(cx);
            m.pick(true, vec![0], cx);
            assert_eq!(m.field_display_text("name"), "Sign");
            m.edit_field("fontsize", "66", cx);

            m.on_external_catalog_setting_changed("SY1 b", cx);
            assert_eq!(m.catalog_name(), "SY1 b");
            let prompt = m.prompt().expect("external cat prompt");
            assert_eq!(
                prompt.detail,
                "The catalogue “SY1 b” is shown now; the changes go to “SY1 a”."
            );
            assert!(m.answer_prompt("apply", cx));
            assert_eq!(
                m.catalogs().find(b"SY1 a", b"Sign").unwrap().fontsize,
                b"66"
            );
            assert_eq!(
                m.catalogs().find(b"SY1 b", b"Sign").unwrap().fontsize,
                b"41"
            );
            assert_eq!(m.catalog_name(), "SY1 b");
            assert!(m.is_editing_store());
            assert!(!m.is_dirty());
            assert!(m.delete_catalog("SY1 a", "mine", cx));
            assert!(m.delete_catalog("SY1 b", "mine", cx));
            m.close_manager(cx);
            assert!(!m.is_visible());
        });
    });
}

// parity: ShellTest::styleManagerMovesARepeatedName
#[gpui::test]
fn style_manager_moves_a_repeated_name(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-repeated");
    let cat_dir = dir.join("styles");
    let repeated_ass = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Dup,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Mid,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Dup,Arial,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Mid,,0,0,0,,a
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "repeated.ass", repeated_ass, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        let sizes = |cx: &gpui::App| -> Vec<String> {
            document_styles(session.read(cx).session())
                .unwrap()
                .into_iter()
                .map(|s| {
                    format!(
                        "{} {}",
                        String::from_utf8_lossy(&s.name),
                        String::from_utf8_lossy(&s.fontsize)
                    )
                })
                .collect()
        };

        mgr.update(cx, |m, cx| {
            m.open_manager(cx);
            m.pick(false, vec![0], cx);
            assert_eq!(m.field_display_text("fontsize"), "20");

            m.move_selected_styles(false, StyleMove::Down, cx);
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 20", "Dup 30"]);
            assert_eq!(m.doc_selected(), &[1]);
            assert_eq!(m.field_display_text("fontsize"), "20");
            m.edit_field("fontsize", "25", cx);
            assert!(m.apply_enabled(cx));
            assert!(m.apply_edit(cx));
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 25", "Dup 30"]);

            m.edit_field("fontsize", "26", cx);
            m.move_selected_styles(false, StyleMove::Down, cx);
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 30", "Dup 25"]);
            assert_eq!(m.doc_selected(), &[2]);
            assert!(m.is_dirty());
            assert_eq!(m.field_display_text("fontsize"), "26");
            assert!(m.apply_edit(cx));
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 30", "Dup 26"]);

            m.edit_field("shadow", "5", cx);
        });

        assert!(session.update(cx, |s, cx| s.undo(cx)));
        mgr.update(cx, |m, cx| {
            m.sync_after_document_change(cx);
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 30", "Dup 25"]);
            assert_eq!(m.field_display_text("fontsize"), "25");
            assert_eq!(m.doc_selected(), &[2]);
            assert!(m.is_dirty());
            assert!(m.apply_edit(cx));
            let shadows: Vec<String> = document_styles(session.read(cx).session())
                .unwrap()
                .into_iter()
                .map(|s| String::from_utf8_lossy(&s.shadow).into_owned())
                .collect();
            assert_eq!(sizes(cx), vec!["Mid 40", "Dup 30", "Dup 25"]);
            assert_eq!(shadows, vec!["2", "2", "5"]);

            m.sort_list(false, cx);
            assert_eq!(sizes(cx), vec!["Dup 30", "Dup 25", "Mid 40"]);
            assert_eq!(m.doc_selected(), &[1]);
            assert_eq!(m.field_display_text("fontsize"), "25");
            m.close_manager(cx);
            assert!(!m.is_visible());
        });
    });
}

// parity: ShellTest::styleManagerAndRemoveTagsFitASmallScreenWithRoom
#[gpui::test]
fn style_manager_and_remove_tags_fit_a_small_screen_with_room(_cx: &mut TestAppContext) {
    for name in ["styleManager", "removeTagsDialog"] {
        let bounds = dialog_natural_bounds(name);
        assert!(bounds.natural_height > 0.0);
        assert!(bounds.natural_height <= 640.0, "{name}");
        assert!(bounds.natural_width <= 1366.0 - 160.0, "{name}");
    }
    let autosaves = dialog_natural_bounds("autosavesWindow");
    assert!(autosaves.natural_height <= 300.0);
    assert!((autosaves.body_x - 24.0).abs() < 0.01);
    assert!((autosaves.body_width - (autosaves.natural_width - 48.0)).abs() < 0.01);
}

// parity: ShellTest::stylePreviewDrawsTheTextOnTheDimmedFrame
#[gpui::test]
fn style_preview_draws_the_text_on_the_dimmed_frame(_cx: &mut TestAppContext) {
    let mut frame = PreviewFrame {
        width: 320,
        height: 240,
        stride: 320 * 4,
        bgra: vec![0u8; 320 * 240 * 4],
    };
    for px in frame.bgra.as_chunks_mut::<4>().0 {
        px[0] = 100;
        px[1] = 150;
        px[2] = 200;
        px[3] = 255;
    }
    let dimmed = (160u8, 120u8, 80u8);
    let mut renderer = SyntheticStyleRenderer::new();
    let mut style = default_style(b"Default".to_vec());
    let play_res = [("PlayResX", "320"), ("PlayResY", "240")];
    let t1 = PreviewTarget {
        width: 200,
        height: 116,
        scale: 1.0,
    };
    let t2 = PreviewTarget {
        width: 200,
        height: 116,
        scale: 2.0,
    };

    let empty = render_style_on_frame(&mut renderer, &style, &frame, &play_res, t1, "");
    assert_eq!((empty.width, empty.height), (200, 116));
    assert!(empty.text_box.is_empty());
    for (x, y) in [(0, 0), (100, 58), (199, 115)] {
        assert_eq!(empty.pixel_rgb(x, y), dimmed);
    }

    style.alignment = b"7".to_vec();
    style.primary = Colour {
        r: 255,
        g: 255,
        b: 255,
        a: 0,
    };
    let top_left = render_style_on_frame(&mut renderer, &style, &frame, &play_res, t1, "Wafer");
    assert_eq!((top_left.width, top_left.height), (200, 116));
    assert!(!top_left.text_box.is_empty());
    let canvas = PreviewRect {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 116.0,
    };
    assert!(canvas.contains_rect(&top_left.text_box));
    assert!(top_left.text_box.x < 40.0 && top_left.text_box.y < 40.0);
    let mut lit = 0usize;
    for y in 0..40 {
        for x in 0..100 {
            if top_left.pixel_rgb(x, y) != dimmed {
                lit += 1;
            }
        }
    }
    assert!(lit > 20);
    assert_eq!(top_left.pixel_rgb(199, 115), dimmed);

    let no_play_res = render_style_on_frame(&mut renderer, &style, &frame, &[], t1, "Wafer");
    assert_ne!(no_play_res.bgra, top_left.bgra);

    let single = top_left.text_box;
    let doubled = render_style_on_frame(&mut renderer, &style, &frame, &play_res, t2, "Wafer");
    assert!((doubled.text_box.x - (single.x + 40.0) / 2.0).abs() < 0.01);
    assert!((doubled.text_box.y - single.y / 2.0).abs() < 0.01);
    assert!((doubled.text_box.width - single.width / 2.0).abs() < 0.01);
    assert!((doubled.text_box.height - single.height / 2.0).abs() < 0.01);
    assert_eq!((doubled.width, doubled.height), (400, 232));
    assert!((doubled.device_pixel_ratio - 2.0).abs() < 0.001);
    assert_eq!(doubled.pixel_rgb(39, 0), (0, 0, 0));
    assert_eq!(doubled.pixel_rgb(40, 231), dimmed);
    assert_eq!(doubled.pixel_rgb(360, 0), (0, 0, 0));
}

// parity: ShellTest::stylePreviewShowsTheVideoFrameAndItsLine
#[gpui::test]
fn style_preview_shows_the_video_frame_and_its_line(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-preview-video");
    let cat_dir = dir.join("styles");
    let ass = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 240

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,one
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,two
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-video.ass", ass, cx);
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        let mut renderer = SyntheticStyleRenderer::new();

        mgr.update(cx, |m, cx| {
            m.open_manager(cx);
            m.pick(false, vec![0], cx);
            let chip = m.render_style_preview(
                &mut renderer,
                None,
                None,
                PreviewTarget {
                    width: 200,
                    height: 116,
                    scale: 1.0,
                },
                "one",
                cx,
            );
            assert!(m.preview_key() > 0);
            assert!(m.preview_chip().is_empty());
            assert!(chip.is_none());
        });

        env.media.update(cx, |media, cx| {
            media.set_video(
                None,
                VideoMetadata {
                    width: 320,
                    height: 240,
                    frame_count: 100,
                    duration_ms: 4000,
                    ..VideoMetadata::default()
                },
                Timecodes::cfr(25, 1, 100),
                Vec::new(),
                cx,
            );
            media.set_current_frame(Some(0), cx);
            media.seek_ms(0, Instant::now(), cx);
        });

        let frame = PreviewFrame {
            width: 320,
            height: 240,
            stride: 320 * 4,
            bgra: vec![120u8; 320 * 240 * 4],
        };
        let media_snapshot_0 = env.media.read(cx);
        let expected_0 =
            format_preview_chip(1, media_snapshot_0.timeline().ms_at_frame(0).unwrap());

        mgr.update(cx, |m, cx| {
            let chip = m.render_style_preview(
                &mut renderer,
                Some(&frame),
                Some(&env.media),
                PreviewTarget {
                    width: 200,
                    height: 116,
                    scale: 2.0,
                },
                "one",
                cx,
            );
            assert_eq!(m.preview_chip(), expected_0);
            assert!(chip.is_some());
            let prev = m.last_preview().expect("preview");
            assert_eq!((prev.width, prev.height), (400, 232));
        });

        env.media.update(cx, |media, cx| {
            media.set_current_frame(Some(37), cx);
            media.seek_ms(1500, Instant::now(), cx);
        });
        let expected_1 = format_preview_chip(
            1,
            env.media
                .read(cx)
                .timeline()
                .ms_at_frame(env.media.read(cx).current_frame().unwrap())
                .unwrap(),
        );
        assert_ne!(expected_1, expected_0);
        mgr.update(cx, |m, cx| {
            let _ = m.render_style_preview(
                &mut renderer,
                Some(&frame),
                Some(&env.media),
                PreviewTarget {
                    width: 200,
                    height: 116,
                    scale: 2.0,
                },
                "two",
                cx,
            );
            assert_eq!(m.preview_chip(), expected_1);
        });
    });
}

// parity: ShellTest::stylePreviewChipMovesAboveTheText
#[gpui::test]
fn style_preview_chip_moves_above_the_text(cx: &mut TestAppContext) {
    let dir = temp_dir("sm-preview-chip");
    let cat_dir = dir.join("styles");
    let ass = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1280
PlayResY: 720

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,one
";
    cx.update(|cx| {
        let env = setup_env(cx, cat_dir.clone());
        open_ass_in_workspace(&env.workspace, &dir, "style-chip.ass", ass, cx);
        env.media.update(cx, |media, cx| {
            media.set_video(
                None,
                VideoMetadata {
                    width: 320,
                    height: 180,
                    frame_count: 50,
                    duration_ms: 2000,
                    ..VideoMetadata::default()
                },
                Timecodes::cfr(25, 1, 50),
                Vec::new(),
                cx,
            );
            media.set_current_frame(Some(0), cx);
            media.seek_ms(0, Instant::now(), cx);
        });
        let mgr = cx.new(|cx| {
            StyleManagerView::new(
                cat_dir.clone(),
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                cx,
            )
        });
        let frame = PreviewFrame {
            width: 320,
            height: 180,
            stride: 320 * 4,
            bgra: vec![100u8; 320 * 180 * 4],
        };
        let mut renderer = SyntheticStyleRenderer::new();

        mgr.update(cx, |m, cx| {
            m.open_manager(cx);
            m.pick(false, vec![0], cx);

            let target = PreviewTarget {
                width: 320,
                height: 180,
                scale: 1.0,
            };
            m.edit_field("alignment", "2", cx);
            let key_before = m.preview_key();
            let chip_center = m
                .render_style_preview(
                    &mut renderer,
                    Some(&frame),
                    Some(&env.media),
                    target,
                    "Wafer",
                    cx,
                )
                .expect("chip");
            assert_eq!(m.preview_key(), key_before + 1);
            assert!(!chip_center.over_text);
            assert!(chip_center.y > 90.0);

            m.edit_field("alignment", "3", cx);
            let key_before = m.preview_key();
            let chip_right = m
                .render_style_preview(
                    &mut renderer,
                    Some(&frame),
                    Some(&env.media),
                    target,
                    "Wafer",
                    cx,
                )
                .expect("chip");
            assert_eq!(m.preview_key(), key_before + 1);
            assert!(chip_right.over_text);
            assert!(chip_right.y < 90.0);
            assert!(((chip_right.x + chip_right.width) - (320.0 - 6.0)).abs() < 0.01);
        });
    });
}

// parity: ShellTest::resampleLetterboxesCropsAndConvertsTheMatrix
#[gpui::test]
fn resample_letterboxes_crops_and_converts_the_matrix(cx: &mut TestAppContext) {
    let dir = temp_dir("resample-edges");
    let ass = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1440
PlayResY: 1080
YCbCr Matrix: TV.601

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,50)\\c&H0000FF&}a
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "resample-edges.ass", ass, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let steps = session.read(cx).history_steps().len();
        let dlg = cx.new(|cx| ResampleDialogView::new(env.workspace.clone(), cx));

        dlg.update(cx, |d, cx| {
            assert!(d.open(cx));
            assert!(d.is_visible());
            d.set_target_resolution(1920, 1080, cx);
            assert!(d.aspect_section_visible());
            assert!(d.edges_visible());
            assert_eq!(
                d.aspect_hint(cx),
                "Text keeps its proportions. Positions follow the new picture."
            );

            d.set_aspect(ResampleAspectMode::Letterbox, cx);
            assert_eq!(d.edges().left, 240);
            assert_eq!(d.edges().right, 240);
            assert_eq!(d.edges().top, 0);
            assert_eq!(
                d.aspect_hint(cx),
                "The video adds bars around the picture the subtitles were made for. Signs stay on what they mark."
            );
            assert_eq!(d.edges_summary(), "Left 240 · Right 240");

            d.set_aspect(ResampleAspectMode::Crop, cx);
            assert_eq!(d.edges().left, 0);
            assert_eq!(d.edges().top, -135);
            assert_eq!(d.edges().bottom, -135);

            d.set_edges_expanded(true, cx);
            assert!(!d.edge_bottom_enabled());
            d.set_edge_top(10, cx);
            assert_eq!(d.aspect(), ResampleAspectMode::Custom);
            assert!(d.is_visible());
            assert_eq!(d.edges().top, 10);
            assert_eq!(d.edges().bottom, 10);
            assert_eq!(d.aspect_hint(cx), "Custom edges. Text keeps its proportions.");

            d.set_aspect(ResampleAspectMode::Letterbox, cx);
            let choices = d.matrix_choices(cx);
            assert_eq!(choices[0].text, "Keep TV.601");
            let tv709 = choices
                .iter()
                .find(|c| c.value == "TV.709")
                .expect("TV.709 choice");
            d.set_matrix(tv709.value.clone(), cx);
            assert!(d.apply(cx));
            assert!(!d.is_visible());
        });

        assert_eq!(session.read(cx).history_steps().len(), steps + 1);
        let doc = session.read(cx).document();
        assert_eq!(
            String::from_utf8_lossy(&doc.lines().next().unwrap().text),
            "{\\pos(340,50)\\c&H0019FF&}a"
        );
        assert_eq!(doc.script_info(b"YCbCr Matrix"), Some(b"TV.709".as_slice()));
        assert_eq!(doc.script_info(b"PlayResX"), Some(b"1920".as_slice()));
    });
}

// parity: ShellTest::resampleAdjustsThreeDRotations
#[gpui::test]
fn resample_adjusts_three_d_rotations(cx: &mut TestAppContext) {
    let dir = temp_dir("resample-3d");
    let ass = "\
[Script Info]
PlayResX: 640
PlayResY: 360

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(320,180)\\frx30}Sign
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "resample-3d.ass", ass, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let dlg = cx.new(|cx| ResampleDialogView::new(env.workspace.clone(), cx));

        dlg.update(cx, |d, cx| {
            assert!(d.open(cx));
            assert!(d.adjust_rotations_visible());
            assert!(d.adjust_rotations());
            d.set_adjust_rotations(false, cx);
            d.set_target_resolution(1280, 720, cx);
            assert!(d.apply(cx));
            assert!(!d.is_visible());
        });
        assert_eq!(
            String::from_utf8_lossy(&session.read(cx).document().lines().next().unwrap().text),
            "{\\pos(640,360)\\frx30}Sign"
        );

        dlg.update(cx, |d, cx| {
            assert!(d.open(cx));
            assert!(d.adjust_rotations_visible());
            assert!(d.adjust_rotations());
            d.set_target_resolution(1920, 1080, cx);
            assert!(d.apply(cx));
            assert!(!d.is_visible());
        });
        let text =
            String::from_utf8_lossy(&session.read(cx).document().lines().next().unwrap().text)
                .into_owned();
        assert!(text.starts_with("{\\pos(960,540)\\org(960,540)"), "{text}");
        assert!(!text.contains("\\frx30}"), "{text}");
        assert_eq!(
            session.read(cx).history_steps().last().unwrap().name,
            b"Changing subtitles resolution"
        );
    });
}

// parity: ShellTest::fpsWindowScalesEveryTime
#[gpui::test]
fn fps_window_scales_every_time(cx: &mut TestAppContext) {
    let dir = temp_dir("fps-window");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:10.00,0:00:20.00,Default,,0,0,0,,x
";
    let (env, first_id, session, dlg) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (first_id, _) = open_ass_in_workspace(&env.workspace, &dir, "g11.ass", ass, cx);
        let session = env.workspace.read(cx).session_entity(first_id).unwrap();
        let dlg = cx.new(|cx| SetNewFpsDialogView::new(env.workspace.clone(), cx));

        dlg.update(cx, |d, cx| {
            assert!(!d.is_visible());
            assert!(d.open(cx));
            assert!(d.is_visible());
            assert_eq!(d.title(cx), "Set new FPS");
            assert_eq!(d.old_fps.edit_text, "23.976");
            assert_eq!(d.new_fps.edit_text, "25");
            assert_eq!(d.ok_label(cx), "Change FPS");
            assert_eq!(
                d.scale_text(cx).as_deref(),
                Some("Every start and end time × 0.959")
            );

            d.set_old_fps("25", cx);
            d.set_new_fps("50", cx);
            assert_eq!(
                d.scale_text(cx).as_deref(),
                Some("Every start and end time × 0.500")
            );
            assert!(d.apply(cx));
            assert!(!d.is_visible());
        });

        let line = session.read(cx).document().lines().next().unwrap();
        assert_eq!(line.start.value.microseconds(), 5_000_000);
        assert_eq!(line.end.value.microseconds(), 10_000_000);

        dlg.update(cx, |d, cx| {
            assert!(d.open(cx));
            assert_eq!(d.new_fps.edit_text, "25");
            for bad in [".", "", "0", "0.0"] {
                d.set_new_fps(bad, cx);
                assert!(d.new_fps_problem(cx).is_some(), "{bad}");
                assert!(d.scale_text(cx).is_none(), "{bad}");
                assert!(!d.ok_enabled(), "{bad}");
            }
            assert_eq!(
                d.new_fps_problem(cx).as_deref(),
                Some("Type a frame rate, such as 25.")
            );
            assert!(!d.press_return(cx));
            assert!(d.is_visible());
            assert_eq!(
                session
                    .read(cx)
                    .document()
                    .lines()
                    .next()
                    .unwrap()
                    .start
                    .value
                    .microseconds(),
                5_000_000
            );

            d.set_new_fps(".5", cx);
            assert!(d.ok_enabled());
            d.set_old_fps(".", cx);
            assert!(d.old_fps_problem(cx).is_some());
            assert!(!d.ok_enabled());

            d.press_escape(cx);
            assert!(!d.is_visible());
            assert_eq!(
                session
                    .read(cx)
                    .document()
                    .lines()
                    .next()
                    .unwrap()
                    .start
                    .value
                    .microseconds(),
                5_000_000
            );

            assert!(d.open(cx));
            assert!(d.is_visible());
        });

        open_ass_in_workspace(&env.workspace, &dir, "second.ass", ass, cx);
        (env, first_id, session, dlg)
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert!(!dlg.read(cx).is_visible());
        assert_eq!(
            session
                .read(cx)
                .document()
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            5_000_000
        );
        env.workspace
            .update(cx, |ws, cx| ws.set_active(first_id, cx));
        assert_eq!(env.workspace.read(cx).active_document(), Some(first_id));
    });
}

// parity: ShellTest::setNewFpsBoxesTakeTypingAfterAClick
#[gpui::test]
fn set_new_fps_boxes_take_typing_after_a_click(cx: &mut TestAppContext) {
    let dir = temp_dir("fps-typing");
    let ass = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:10.00,0:00:20.00,Default,,0,0,0,,x
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "fps-typing.ass", ass, cx);
        let dlg = cx.new(|cx| SetNewFpsDialogView::new(env.workspace.clone(), cx));
        dlg.update(cx, |d, cx| {
            assert!(d.open(cx));
            for combo in [&mut d.old_fps, &mut d.new_fps] {
                combo.click_arrow();
                assert!(combo.popup_open);
                combo.close_popup();
                assert!(!combo.popup_open);
                let before = combo.edit_text.clone();
                assert!(combo.type_text("9"));
                assert_eq!(combo.edit_text, format!("{before}9"));
            }
        });
    });
}

// parity: ShellTest::conversionFrameRateBoxTakesTypingAfterAClick
#[gpui::test]
fn conversion_frame_rate_box_takes_typing_after_a_click(_cx: &mut TestAppContext) {
    let choices: Vec<String> = STANDARD_FPS_CHOICES.iter().map(|&s| s.to_owned()).collect();
    let mut combo = EditableComboState::new("23.976", choices);
    combo.click_arrow();
    assert!(combo.popup_open);
    combo.close_popup();
    assert!(!combo.popup_open);
    assert!(combo.editor_focused);
    assert!(combo.type_text("5"));
    assert_eq!(combo.edit_text, "23.9765");
}
