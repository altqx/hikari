#![forbid(unsafe_code)]

mod common;

use std::collections::BTreeSet;
use std::fs;

use common::{open_ass_in_workspace, setup_env, temp_dir};
use gpui::{AppContext as _, TestAppContext};
use hikari_document::Selection;
use hikari_export::{
    ExportFormat, ExportOptions, SRV3_GLOW, SRV3_HARD_SHADOW, SRV3_SOFT_SHADOW, export_document,
};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandRegistry, MenuItem, default_menu_bar, set_active_theme,
};
use hikari_subtitle::SubtitleFormat;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_tools::export_steps::{ExportStep, ExportStepValue};
use hikari_tools_ui::{
    BASE_DIALOG_HEIGHT_PX, EXPORT_COMMAND_ID, EXPORT_ENCODINGS, ExportDialogView, ExportLineScope,
    ExportQuestionKind, FOOTER_BUTTON_GAP_PX, NOTHING_LOST_BANNER_HEIGHT_PX, Srv3ColourSlot,
    save_export_recipe_to_settings,
};

const K_SUBTITLES: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}first{\\i0}
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\clip(0,0,10,10)}second
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\fad(100,100)\\frz10}third
";

const K_PLAIN: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,third
";

const K_YOUTUBE: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,2,0,8,10,10,10,1
Style: YTGlow,Arial,48,&H00FFFFFF,&H000000FF,&H00101010,&H00000000,0,0,0,0,100,100,0,0,1,0,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}ka{\\k50}ra
Dialogue: 0,0:00:02.00,0:00:03.00,YTGlow,,0,0,0,,glow
";

// parity: ExportDialogTest::exportAsComesRightAfterSaveAs
#[gpui::test]
fn export_as_comes_right_after_save_as(cx: &mut TestAppContext) {
    let dir = temp_dir("export-menu");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let menu = default_menu_bar();
        let file_menu = menu
            .menus
            .iter()
            .find(|m| m.id == "file")
            .expect("File menu");
        let cmds: Vec<&str> = file_menu
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Command { command_id, .. } => Some(command_id.as_ref()),
                _ => None,
            })
            .collect();
        let save_as_idx = cmds
            .iter()
            .position(|&c| c == "GLOBAL_SAVE_SUBS_AS")
            .expect("Save As");
        let export_idx = cmds
            .iter()
            .position(|&c| c == EXPORT_COMMAND_ID)
            .expect("Export As");
        assert!(export_idx > save_as_idx);

        let reg = cx.global::<CommandRegistry>();
        assert!(matches!(
            reg.availability(EXPORT_COMMAND_ID, cx),
            CommandAvailability::Disabled(_)
        ));
        open_ass_in_workspace(&env.workspace, &dir, "one.ass", K_SUBTITLES, cx);
        let reg = cx.global::<CommandRegistry>();
        assert_eq!(
            reg.availability(EXPORT_COMMAND_ID, cx),
            CommandAvailability::Enabled
        );
    });
}

// parity: ExportDialogTest::writesACopyAndLeavesTheDocumentAsItWas
#[gpui::test]
fn writes_a_copy_and_leaves_the_document_as_it_was(cx: &mut TestAppContext) {
    let dir = temp_dir("export-copy");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (_, source) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let rev_before = session_entity.read(cx).session().revision();

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("episode.vtt");
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.destination(), dir.join("episode.srt").to_string_lossy());
            d.choose("vtt", out.to_string_lossy(), cx);
            d.set_vtt_styles(false, cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(
                d.report().summary,
                "Saved. 2 lines lost something WebVTT can’t carry."
            );
            assert_eq!(d.report().skipped, "1 comment line skipped.");
        });

        let written = fs::read_to_string(&out).expect("read vtt");
        assert_eq!(
            written,
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<i>first</i>\n\n00:00:02.000 --> 00:00:03.000\nsecond\n\n00:00:03.000 --> 00:00:04.000\nthird\n"
        );
        assert_eq!(session_entity.read(cx).session().revision(), rev_before);
        assert_eq!(
            session_entity.read(cx).document().parts().format,
            SubtitleFormat::Ass
        );
        assert_eq!(fs::read_to_string(&source).expect("source"), K_SUBTITLES);
    });
}

// parity: ExportDialogTest::theReportShowsEachLine
#[gpui::test]
fn the_report_shows_each_line(cx: &mut TestAppContext) {
    let dir = temp_dir("export-report");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "report.ass", K_SUBTITLES, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let lines: Vec<_> = session_entity
            .read(cx)
            .document()
            .lines()
            .map(|l| l.id)
            .collect();

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", dir.join("report.srt").to_string_lossy(), cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(d.report().notes.len(), 2);
            assert_eq!(d.report().notes[0].number, 3);
            assert_eq!(d.report().notes[0].losses, "Clip removed");
            assert_eq!(d.report().notes[1].number, 4);
            assert_eq!(
                d.report().notes[1].losses,
                "Fade removed; Rotation or shearing removed"
            );
            assert_eq!(
                d.report().summary,
                "Saved. 2 lines lost something SRT can’t carry."
            );
            let groups: Vec<String> = d
                .report()
                .lost
                .iter()
                .map(|r| format!("{}:{}", r.group, r.number))
                .collect();
            assert_eq!(groups, vec!["Clip · 1:3", "Fade · 1:4", "Rotation · 1:4"]);
            assert!(d.click_loss_row(1, cx));
        });
        assert_eq!(session_entity.read(cx).selection().active, Some(lines[3]));
    });
}

// parity: ExportDialogTest::anExistingFileIsReplacedOnlyWhenAsked
#[gpui::test]
fn an_existing_file_is_replaced_only_when_asked(cx: &mut TestAppContext) {
    let dir = temp_dir("export-replace");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "replace.ass", K_SUBTITLES, cx);
        let out = dir.join("replace.txt");
        fs::write(&out, "keep me").expect("seed file");

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("text", out.to_string_lossy(), cx);
            assert!(!d.run_export(cx));
            assert_eq!(
                d.question().map(|q| q.kind),
                Some(ExportQuestionKind::ReplaceExisting)
            );
            d.answer_question("cancel", cx);
            assert!(!d.reported());
        });
        assert_eq!(fs::read_to_string(&out).expect("keep"), "keep me");

        dialog.update(cx, |d, cx| {
            assert!(!d.run_export(cx));
            assert!(d.question().is_some());
            d.answer_question("replace", cx);
            assert!(d.reported());
        });
        assert_eq!(
            fs::read_to_string(&out).expect("replaced"),
            "first\nsecond\nthird\n"
        );
    });
}

// parity: ExportDialogTest::onlyTheSelectedLines
#[gpui::test]
fn only_the_selected_lines(cx: &mut TestAppContext) {
    let dir = temp_dir("export-selected");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "selected.ass", K_SUBTITLES, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let target_id = session_entity
            .read(cx)
            .document()
            .lines()
            .nth(2)
            .expect("line 2")
            .id;
        session_entity.update(cx, |doc, cx| {
            let mut set = BTreeSet::new();
            set.insert(target_id);
            doc.set_selection(
                Selection {
                    active: Some(target_id),
                    selected: set,
                    anchor: Some(target_id),
                    extent: Some(target_id),
                },
                cx,
            );
        });

        let out = dir.join("selected.txt");
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("text", out.to_string_lossy(), cx);
            d.set_line_scope(ExportLineScope::Selected, cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
        });
        assert_eq!(fs::read_to_string(&out).expect("selected out"), "second\n");
    });
}

// parity: ExportDialogTest::theChoiceIsRememberedPerDocument
#[gpui::test]
fn the_choice_is_remembered_per_document(cx: &mut TestAppContext) {
    let dir = temp_dir("export-remembered");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc1, _) =
            open_ass_in_workspace(&env.workspace, &dir, "remembered.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let sub_out = dir.join("remembered.sub");
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("microdvd", sub_out.to_string_lossy(), cx);
            d.set_fps_text("25", cx);
            d.set_merge_overlaps(true, cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            d.close(cx);
            assert!(!d.is_visible());
        });
        assert_eq!(
            fs::read(&sub_out).expect("sub"),
            b"{25}{50}{y:i}first\r\n{50}{75}second\r\n{75}{100}third\r\n"
        );

        open_ass_in_workspace(&env.workspace, &dir, "other.ass", K_SUBTITLES, cx);
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("sbv", dir.join("other.sbv").to_string_lossy(), cx);
            assert!(d.run_export(cx));
            d.close(cx);
        });

        env.workspace.update(cx, |ws, cx| {
            assert!(ws.set_active(doc1, cx));
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.format_id(), "microdvd");
            assert_eq!(d.fps_text(), "25");
            assert!(d.options().merge_overlaps);
            assert!(!d.close_visible());
            d.close(cx);
        });

        open_ass_in_workspace(&env.workspace, &dir, "new.ass", K_SUBTITLES, cx);
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.format_id(), "sbv");
            assert_eq!(d.destination(), dir.join("new.sbv").to_string_lossy());
        });
    });
}

// parity: ExportDialogTest::aTextExportTakesAnEncodingAndAsksAboutWhatItCannotHold
#[gpui::test]
fn a_text_export_takes_an_encoding_and_asks_about_what_it_cannot_hold(cx: &mut TestAppContext) {
    let dir = temp_dir("export-encoding");
    let encoded_ass = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,日本語
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,café ☃
";
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "encoded.ass", encoded_ass, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("encoded.txt");
        let shift_jis = EXPORT_ENCODINGS
            .iter()
            .position(|e| e.name == "Shift_JIS")
            .expect("Shift_JIS");
        assert_eq!(EXPORT_ENCODINGS.len(), 17);
        assert_eq!(EXPORT_ENCODINGS[0].name, "UTF-8");
        assert!(shift_jis > 0);

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("vtt", out.to_string_lossy(), cx);
            assert!(!d.encoding_visible());
            d.choose("text", out.to_string_lossy(), cx);
            assert!(d.encoding_visible());
            assert_eq!(d.encoding_index(), 0);
            d.set_encoding_index(shift_jis, cx);
            assert!(!d.run_export(cx));
            let q = d.question().expect("unencodable prompt");
            assert_eq!(q.kind, ExportQuestionKind::UnencodableChars);
            assert!(q.detail.ends_with(": é ☃"), "got: {}", q.detail);
            d.answer_question("cancel", cx);
            assert!(!out.exists());

            assert!(!d.run_export(cx));
            assert!(d.question().is_some());
            d.answer_question("write", cx);
            assert!(d.reported());
            d.close(cx);
        });

        let written = fs::read(&out).expect("shift-jis bytes");
        assert!(written.starts_with(b"\x93\xfa\x96\x7b\x8c\xea\ncaf"));

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.encoding_index(), shift_jis);
        });
    });
}

// parity: ExportDialogTest::aFrameRateIsNeededForMicroDvd
#[gpui::test]
fn a_frame_rate_is_needed_for_micro_dvd(cx: &mut TestAppContext) {
    let dir = temp_dir("export-fps");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "fps.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("microdvd", dir.join("fps.sub").to_string_lossy(), cx);
            d.set_fps_text("0", cx);
            assert!(!d.run_enabled());
            d.choose("srt", dir.join("fps.srt").to_string_lossy(), cx);
            assert!(d.run_enabled());
        });
    });
}

// parity: ExportDialogTest::ttmlTakesALanguageFramesAndTheNetflixStyle
#[gpui::test]
fn ttml_takes_a_language_frames_and_the_netflix_style(cx: &mut TestAppContext) {
    let dir = temp_dir("export-ttml");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "timed.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("timed.ttml");
        let dfxp = dir.join("timed.dfxp");

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("ttml", out.to_string_lossy(), cx);
            assert!(d.ttml_netflix_visible());
            assert!(d.ttml_frames_visible());
            assert!(d.language_visible());
            assert!(!d.fps_visible());
            assert!(!d.merge_visible());

            d.set_language("pt BR", cx);
            assert!(!d.run_export(cx));
            assert_eq!(
                d.problem(),
                "Enter a language code such as en or pt-BR, or leave it empty."
            );
            assert!(!out.exists());

            d.set_language("pt-BR", cx);
            d.set_ttml_frames(true, cx);
            assert!(d.fps_visible());
            d.set_fps_text("25", cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            d.close(cx);
        });

        let ttml = fs::read_to_string(&out).expect("ttml");
        assert!(ttml.contains(
            "xml:lang=\"pt-BR\" ttp:profile=\"http://www.w3.org/ns/ttml/profile/imsc1/text\" ttp:frameRate=\"25\">"
        ));
        assert!(ttml.contains(
            "<p begin=\"25f\" end=\"50f\" region=\"bottom\" style=\"Default\" tts:textAlign=\"center\"><span tts:fontStyle=\"italic\">first</span></p>"
        ));

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.format_id(), "ttml");
            assert_eq!(d.language_text(), "pt-BR");
            assert!(d.options().ttml_frames);
            assert_eq!(d.fps_text(), "25");

            d.set_ttml_netflix(true, cx);
            assert!(!d.ttml_frames_visible());
            assert!(d.fps_visible());
            d.choose("dfxp", dfxp.to_string_lossy(), cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(d.report().notes.len(), 2);
            assert_eq!(d.report().notes[0].losses, "Clip removed");
        });

        let netflix = fs::read_to_string(&dfxp).expect("dfxp");
        assert!(!netflix.contains("ttp:profile"));
        assert!(netflix.contains("ttp:frameRate=\"25\">"));
        assert!(!netflix.contains("tts:color"));
    });
}

// parity: ExportDialogTest::srv3IsYtSubConvertersConversionWithItsDropsReported
#[gpui::test]
fn srv3_is_yt_sub_converters_conversion_with_its_drops_reported(cx: &mut TestAppContext) {
    let dir = temp_dir("export-srv3");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (_, source) =
            open_ass_in_workspace(&env.workspace, &dir, "youtube.ass", K_SUBTITLES, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let rev_before = session_entity.read(cx).session().revision();

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("youtube.ytt");
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srv3", out.to_string_lossy(), cx);
            assert!(d.srv3_hint_visible());
            assert!(!d.merge_visible());
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(
                d.report().summary,
                "Saved. 2 lines lost something srv3 can’t carry."
            );
            assert_eq!(d.report().notes.len(), 2);
            assert_eq!(d.report().notes[0].losses, "Clip removed");
            assert_eq!(d.report().notes[1].losses, "Rotation or shearing removed");
        });

        let expected = export_document(
            session_entity.read(cx).document(),
            ExportFormat::Srv3,
            &ExportOptions::default(),
        )
        .bytes;
        let written = fs::read(&out).expect("ytt");
        assert_eq!(written, expected);
        assert!(written.starts_with(
            b"\xEF\xBB\xBF<?xml version=\"1.0\" encoding=\"utf-8\"?><timedtext format=\"3\">"
        ));
        assert_eq!(session_entity.read(cx).session().revision(), rev_before);
        assert_eq!(fs::read_to_string(&source).expect("src"), K_SUBTITLES);
    });
}

// parity: ExportDialogTest::srv3StyleOptionsAreSavedOnExportAsOneUndoStep
#[gpui::test]
fn srv3_style_options_are_saved_on_export_as_one_undo_step(cx: &mut TestAppContext) {
    let dir = temp_dir("export-srv3-opts");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "options.ass", K_YOUTUBE, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("options.ytt");
        let reset_out = dir.join("reset.ytt");

        let srv3_key = |cx: &gpui::App| -> String {
            session_entity
                .read(cx)
                .document()
                .script_info(b"Hikari srv3 1")
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        };

        let steps_before = session_entity.read(cx).history_steps().len();
        let rev_before = session_entity.read(cx).session().revision();

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srv3", out.to_string_lossy(), cx);
            assert!(d.srv3_styles_visible());
            assert!(d.srv3_row_visible(0));
            assert!(!d.srv3_row_visible(1));
            assert!(d.srv3_row_visible(2));
            assert!(d.srv3_show_all_visible());
            d.set_srv3_show_all(true, cx);
            assert!(d.srv3_row_visible(1));
            assert!(!d.srv3_rows()[1].shadows_enabled());
            assert_ne!(d.srv3_rows()[2].options.shadows & SRV3_GLOW, 0);
            assert_ne!(d.srv3_rows()[0].options.shadows & SRV3_SOFT_SHADOW, 0);
            assert!(!d.srv3_rows()[0].colour_enabled(Srv3ColourSlot::Text));
            assert!(!d.srv3_rows()[0].is_custom());

            d.toggle_srv3_shadow(0, SRV3_HARD_SHADOW, cx);
            d.toggle_srv3_karaoke(0, cx);
            assert!(d.srv3_rows()[0].colour_enabled(Srv3ColourSlot::Text));
            assert!(d.srv3_rows()[0].is_custom());

            assert!(d.open_srv3_colour_popover(0, Srv3ColourSlot::Text, cx));
            assert!(d.srv3_popover().opened);
            assert!(!d.srv3_popover().has_alpha);
            assert!(d.srv3_popover().can_clear);
            d.set_srv3_popover_hex("#FFE45C", cx);
            d.accept_srv3_popover(cx);
            assert!(!d.srv3_popover().opened);

            assert!(d.open_srv3_colour_popover(0, Srv3ColourSlot::Outline, cx));
            d.clear_srv3_popover(cx);
            assert!(!d.srv3_popover().opened);

            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(
                d.report().srv3_saved,
                "Style options for 1 style saved in the subtitle file."
            );
            d.close(cx);
        });

        assert_eq!(srv3_key(cx), "Default,soft+hard,karaoke,#FFE45C,,");
        assert_eq!(
            session_entity.read(cx).history_steps().len(),
            steps_before + 1
        );
        assert_ne!(session_entity.read(cx).session().revision(), rev_before);

        let expected = export_document(
            session_entity.read(cx).document(),
            ExportFormat::Srv3,
            &ExportOptions::default(),
        )
        .bytes;
        assert_eq!(fs::read(&out).expect("ytt"), expected);

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_ne!(d.srv3_rows()[0].options.shadows & SRV3_HARD_SHADOW, 0);
            assert!(d.srv3_rows()[0].is_custom());
            d.reset_srv3_row(0, cx);
            assert_eq!(d.srv3_rows()[0].options.shadows & SRV3_HARD_SHADOW, 0);
            d.set_destination(reset_out.to_string_lossy(), cx);
            assert!(d.run_export(cx));
            d.close(cx);
        });
        assert_eq!(srv3_key(cx), "");

        assert!(session_entity.update(cx, |doc, cx| doc.undo(cx)));
        assert_eq!(srv3_key(cx), "Default,soft+hard,karaoke,#FFE45C,,");
    });
}

// parity: ExportDialogTest::srv3OptionsAreDroppedOnCancel
#[gpui::test]
fn srv3_options_are_dropped_on_cancel(cx: &mut TestAppContext) {
    let dir = temp_dir("export-srv3-cancel");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "cancel.ass", K_YOUTUBE, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("session");
        let steps_before = session_entity.read(cx).history_steps().len();

        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srv3", dir.join("cancel.ytt").to_string_lossy(), cx);
            d.toggle_srv3_karaoke(0, cx);
            d.close(cx);
        });
        assert_eq!(session_entity.read(cx).history_steps().len(), steps_before);
        assert!(
            session_entity
                .read(cx)
                .document()
                .script_info(b"Hikari srv3 1")
                .is_none()
        );

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srv3", dir.join("cancel.ytt").to_string_lossy(), cx);
            assert!(!d.srv3_rows()[0].options.karaoke);
        });
    });
}

// parity: ExportDialogTest::aRelativePathIsRefused
#[gpui::test]
fn a_relative_path_is_refused(cx: &mut TestAppContext) {
    let dir = temp_dir("export-relative");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "relative.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", "relative.srt", cx);
            assert!(!d.run_export(cx));
            assert!(!d.problem().is_empty());
            assert!(!d.reported());
        });
    });
}

// parity: ExportDialogTest::aWriteThatFailsOffersAnotherFolder
#[gpui::test]
fn a_write_that_fails_offers_another_folder(cx: &mut TestAppContext) {
    let dir = temp_dir("export-fail-write");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "unwritable.ass", K_SUBTITLES, cx);
        let out = dir.join("no-such-folder").join("unwritable.srt");
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", out.to_string_lossy(), cx);
            assert!(!d.run_export(cx));
            assert!(d.write_failed());
            assert!(d.problem().is_empty());
            assert!(
                d.write_failed_text()
                    .starts_with("Couldn’t write unwritable.srt: ")
            );
            assert!(
                d.problem_details()
                    .starts_with(&format!("{}\n", out.display()))
            );
            assert!(d.run_visible());
            assert!(!d.reported());
        });
    });
}

// parity: ExportDialogTest::reopeningAfterAReportAndAThemeChangePutsTheFormBackAtTheTop
#[gpui::test]
fn reopening_after_a_report_and_a_theme_change_puts_the_form_back_at_the_top(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("export-reopen-theme");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let mut initial_height = 0.0;
        let mut initial_top = 0.0;
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            initial_height = d.dialog_height_px();
            initial_top = d.form_top_px();
            assert_eq!(initial_height, BASE_DIALOG_HEIGHT_PX);
            d.choose("srt", dir.join("episode.srt").to_string_lossy(), cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert!(d.dialog_height_px() > initial_height);
            d.close(cx);
        });

        set_active_theme(
            BuiltinTheme::HighContrastBlack.id(),
            builtin_resolved(BuiltinTheme::HighContrastBlack, &ThemePicks::default()),
            cx,
        );
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.dialog_height_px(), initial_height);
            assert_eq!(d.form_top_px(), initial_top);
            assert!(!d.reported());
        });
    });
}

// parity: ExportDialogTest::nothingLostIsOneSuccessLine
#[gpui::test]
fn nothing_lost_is_one_success_line(cx: &mut TestAppContext) {
    let dir = temp_dir("export-nothing-lost");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "plain.ass", K_PLAIN, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        const {
            assert!(FOOTER_BUTTON_GAP_PX > 0.0 && FOOTER_BUTTON_GAP_PX <= 12.0);
        }
        assert_eq!(NOTHING_LOST_BANNER_HEIGHT_PX, 30.0);

        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", dir.join("plain.srt").to_string_lossy(), cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert!(d.report().nothing_lost);
            assert_eq!(
                d.report().nothing_lost_text,
                "Saved plain.srt · 3 lines · nothing lost"
            );
            assert!(d.show_file_visible());
            assert!(!d.run_visible());
            assert!(d.close_visible());
            assert!(!d.cancel_visible());
        });
    });
}

// parity: ExportDialogTest::beforeExportStartsWithNoStepsAndRunsTheOnesTurnedOn
#[gpui::test]
fn before_export_starts_with_no_steps_and_runs_the_ones_turned_on(cx: &mut TestAppContext) {
    let dir = temp_dir("export-before-steps");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (_, src) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("transformed.srt");
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert_eq!(d.before_export().recipe_label(), "No steps");
            d.before_export_mut().add_steps();
            assert!(d.before_export().steps_visible);
            assert_eq!(d.before_export().show_steps_label(), "Hide steps");
            let idx = d
                .before_export()
                .steps
                .iter()
                .position(|s| s.id == "transform-frame-rate")
                .expect("transform-frame-rate step");
            assert!(d.before_export_mut().set_on(idx, true));
            d.before_export_mut()
                .set_setting(idx, "input", ExportStepValue::Float(25.0));
            d.before_export_mut().set_setting(
                idx,
                "output",
                ExportStepValue::Text("constant".to_owned()),
            );
            d.before_export_mut()
                .set_setting(idx, "outputFps", ExportStepValue::Float(50.0));
            d.choose("srt", out.to_string_lossy(), cx);
            assert!(d.run_export(cx));
            assert!(d.reported());
            assert_eq!(
                d.report().ran_before,
                "Ran before export: Transform frame rate."
            );
        });
        let written = fs::read_to_string(&out).expect("srt");
        assert!(
            written.contains("00:00:02,000 --> 00:00:04,000"),
            "{written}"
        );
        assert_eq!(
            fs::read_to_string(&src).expect("src unchanged"),
            K_SUBTITLES
        );
    });
}

// parity: ExportDialogTest::aFailingStepWritesNothingAndCanBeTurnedOff
#[gpui::test]
fn a_failing_step_writes_nothing_and_can_be_turned_off(cx: &mut TestAppContext) {
    let dir = temp_dir("export-failing-step");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        let out = dir.join("failing.srt");
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.before_export_mut().add_steps();
            let idx = d
                .before_export()
                .steps
                .iter()
                .position(|s| s.id == "transform-frame-rate")
                .expect("transform step");
            d.before_export_mut().set_on(idx, true);
            d.before_export_mut()
                .set_setting(idx, "input", ExportStepValue::Float(25.0));
            d.before_export_mut().set_setting(
                idx,
                "output",
                ExportStepValue::Text("constant".to_owned()),
            );
            d.before_export_mut()
                .set_setting(idx, "outputFps", ExportStepValue::Float(0.0));
            d.choose("srt", out.to_string_lossy(), cx);
            assert!(!d.run_export(cx));
            assert!(!d.reported());
            assert!(!out.exists());
            assert_eq!(
                d.before_export().failed_step_title,
                "Not saved. “Transform frame rate” failed."
            );

            d.turn_off_failed_step_and_retry(cx);
            assert!(d.reported());
            assert!(d.report().ran_before.is_empty());
        });
        let written = fs::read_to_string(&out).expect("srt");
        assert!(
            written.contains("00:00:01,000 --> 00:00:02,000"),
            "{written}"
        );
    });
}

// parity: ExportDialogTest::aSavedRecipeComesBackWithItsStepsAndOrder
#[gpui::test]
fn a_saved_recipe_comes_back_with_its_steps_and_order(cx: &mut TestAppContext) {
    let dir = temp_dir("export-recipe");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.before_export_mut().add_steps();
            let fix_idx = d
                .before_export()
                .steps
                .iter()
                .position(|s| s.id == "fix-styles")
                .expect("fix-styles");
            d.before_export_mut().set_on(fix_idx, true);
            assert!(d.before_export_mut().move_step(fix_idx, 0));
            let made = d.before_export().steps.clone();
            assert_eq!(made[0].id, "fix-styles");

            assert!(d.save_current_recipe(" Release ", "mine", cx));
            assert_eq!(d.before_export().recipe_label(), "Release");
            assert!(!d.before_export().is_changed());
            d.before_export_mut().set_on(0, false);
            assert!(d.before_export().is_changed());

            d.before_export_mut().choose_none();
            assert!(d.choose_saved_recipe("Release", "mine", cx));
            assert_eq!(d.before_export().steps, made);
            assert_eq!(d.before_export().recipe_label(), "Release");
        });
        let stored = env.settings.read(cx).list("export.recipes", WindowId(0));
        assert!(stored[0].contains("\"fix-styles\""));
    });
}

// parity: ExportDialogTest::aLuaStepWhoseScriptIsntLoadedStaysOffAndIsCounted
#[gpui::test]
fn a_lua_step_whose_script_isnt_loaded_stays_off_and_is_counted(cx: &mut TestAppContext) {
    let dir = temp_dir("export-missing-lua");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        save_export_recipe_to_settings(
            &env.settings,
            "Signs",
            "mine",
            vec![ExportStep {
                id: "lua:sign-fx.lua/Sign blur pass".to_owned(),
                on: true,
                settings: Default::default(),
            }],
            cx,
        );
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            assert!(d.choose_saved_recipe("Signs", "mine", cx));
            assert!(!d.before_export().steps[0].on);
            assert_eq!(
                d.before_export().missing_label(),
                "1 step won’t run: its script isn’t loaded."
            );
            assert!(d.run_enabled());
        });
    });
}

#[cfg(unix)]
#[gpui::test]
fn export_refuses_to_overwrite_a_symlink(cx: &mut TestAppContext) {
    let dir = temp_dir("export-symlink");
    let target = dir.join("secret.txt");
    fs::write(&target, "untouched").expect("write target");
    let link = dir.join("out.srt");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = cx.new(|cx| {
            ExportDialogView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        dialog.update(cx, |d, cx| {
            assert!(d.open_for_active_document(cx));
            d.choose("srt", link.to_string_lossy(), cx);
            assert!(!d.run_export(cx));
            assert_eq!(
                d.question().map(|q| q.kind),
                Some(ExportQuestionKind::ReplaceExisting)
            );
            d.answer_question("replace", cx);
            assert!(d.write_failed());
        });
    });
    assert_eq!(
        fs::read_to_string(&target).expect("read target"),
        "untouched"
    );
}
