#![cfg(unix)]
#![forbid(unsafe_code)]

mod common;

use std::collections::HashSet;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{TestEnv, open_ass_in_workspace, setup_env, temp_dir};
use gpui::{
    App, AppContext as _, Entity, Focusable as _, KeyUpEvent, Keystroke, TestAppContext,
    VisualTestContext, px, size,
};
use hikari_document::document_files::ProjectGarbageEdit;
use hikari_document::{LineId, PermitId, SaveCompletion, Selection, StagedOpen, atomic_write};
use hikari_export::{ExportFormat, srv3_style_options};
use hikari_hss_session::open_hss_file;
use hikari_i18n::Pseudo;
use hikari_settings::{MemoryStorage, SettingValue, SettingsStorage as _, WindowId, find_setting};
use hikari_shell::{CommandRegistry, UiFont, WorkspaceEntity, WorkspaceHandle};
use hikari_tools_ui::hss_export::HssVersion;
use hikari_tools_ui::{
    EXPORT_COMMAND_ID, ExportForm, ExportLineScope, ExportPanel, ExportQuestionKind, ShownLines,
    export_filters_to_save,
};
use serde_json::json;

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

fn export_form(env: &TestEnv, cx: &mut App) -> Entity<ExportForm> {
    let document = env
        .workspace
        .read(cx)
        .active_document()
        .expect("a document");
    let (workspace, settings) = (env.workspace.clone(), env.settings.clone());
    cx.new(|cx| ExportForm::new(document, workspace, settings, env.editor_focus.clone(), cx))
}

fn export_panel(cx: &mut TestAppContext) -> (Entity<ExportPanel>, &mut VisualTestContext) {
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let panel = ExportPanel::new(WindowId(0), cx);
        window.focus(&panel.focus_handle(cx), cx);
        panel
    });
    cx.simulate_resize(size(px(300.0), px(700.0)));
    cx.run_until_parked();
    (panel, cx)
}

fn shown_form(panel: &Entity<ExportPanel>, cx: &TestAppContext) -> Entity<ExportForm> {
    panel.read_with(cx, |panel, _| panel.form().expect("a form").clone())
}

fn run(dialog: &Entity<ExportForm>, cx: &mut TestAppContext) {
    dialog.update(cx, |d, cx| d.run_export(cx));
    cx.run_until_parked();
}

fn answer(dialog: &Entity<ExportForm>, answer: &str, cx: &mut TestAppContext) {
    dialog.update(cx, |d, cx| d.answer_question(answer, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn an_export_to_a_link_replaces_the_linked_file_and_keeps_its_permissions(cx: &mut TestAppContext) {
    let dir = temp_dir("export-symlink");
    let target = dir.join("episode.srt");
    fs::write(&target, "earlier").expect("write target");
    fs::set_permissions(&target, Permissions::from_mode(0o640)).expect("set permissions");
    let link = dir.join("out.srt");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");

    let dialog = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srt", link.to_string_lossy(), cx);
        });
        dialog
    });
    run(&dialog, cx);
    assert_eq!(
        dialog.read_with(cx, |d, _| d.question().map(|q| q.kind)),
        Some(ExportQuestionKind::ReplaceExisting)
    );
    answer(&dialog, "replace", cx);
    assert!(!dialog.read_with(cx, |d, _| d.write_failed()));
    assert!(link.is_symlink());
    let written = fs::read_to_string(&target).expect("read target");
    assert!(written.contains("second"), "{written}");
    let mode = fs::metadata(&target).expect("target").permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[gpui::test]
fn the_first_windows_project_does_not_choose_the_format_of_a_file_outside_it(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("export-own-format");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let format = cx.update(|cx| {
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let mut project = MemoryStorage::default();
        let setting = find_setting("export.format").expect("export.format");
        project.write(setting, SettingValue::Text("srt".into()));
        env.settings.update(cx, |settings, cx| {
            settings
                .set("export.format", "vtt", cx)
                .expect("set the user's format");
            settings.open_window(WindowId(0), Some(project), false, cx);
            assert_eq!(settings.text("export.format", WindowId(0)), "srt");
        });
        export_form(&env, cx).read(cx).format()
    });
    assert_eq!(format, ExportFormat::WebVtt);
}

#[gpui::test]
fn a_format_remembered_by_an_earlier_beta_opens_under_its_new_name(cx: &mut TestAppContext) {
    let dir = temp_dir("export-beta-formats");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx));
    for (id, format) in [
        ("txt", ExportFormat::PlainText),
        ("mdvd", ExportFormat::MicroDvd),
        ("tmp", ExportFormat::TMPlayer),
    ] {
        let rows = vec![format!("\t{}", json!({ "format": id }))];
        let opened = cx.update(|cx| {
            env.settings
                .update(cx, |settings, cx| settings.set("export.choices", rows, cx))
                .expect("remember the choice");
            export_form(&env, cx).read(cx).format()
        });
        assert_eq!(opened, format, "{id}");
    }
}

#[gpui::test]
fn every_control_stays_inside_a_side_bar_300_wide(cx: &mut TestAppContext) {
    let dir = temp_dir("export-narrow");
    let long_name = "Signs and songs of the second opening ".repeat(6);
    let script = K_SUBTITLES.replace("Default,", &format!("{},", long_name.trim()));
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &script, cx));
    let layouts = [
        (10.0, Pseudo::None),
        (14.0, Pseudo::None),
        (10.0, Pseudo::RightToLeft),
    ];
    for (points, pseudo) in layouts {
        cx.update(|cx| {
            UiFont::install(hikari_theme::DEFAULT_UI_FONT_FAMILY.into(), points, cx);
            env.i18n.update(cx, |i18n, cx| i18n.set_pseudo(pseudo, cx));
        });
        let (panel, cx) = export_panel(cx);
        shown_form(&panel, cx).update(cx, |form, cx| {
            form.choose("srv3", dir.join("out.ytt").to_string_lossy(), cx);
            form.before_export_mut().add_steps();
            cx.notify();
        });
        cx.run_until_parked();
        for control in [
            "exportSrv3Colour0",
            "exportSrv3Colour2",
            "beforeExportMore",
            "exportOptions",
        ] {
            let bounds = cx.debug_bounds(control).expect(control);
            assert!(
                bounds.left() >= px(0.0) && bounds.right() <= px(300.0),
                "{control} at {bounds:?}, {points} pt, {pseudo:?}"
            );
        }
    }
}

#[gpui::test]
fn a_refused_srv3_export_leaves_the_file_there_alone(cx: &mut TestAppContext) {
    let dir = temp_dir("export-refused");
    let target = dir.join("episode.ytt");
    fs::write(&target, "the earlier export").expect("write target");
    let without_styles = "[Script Info]\nPlayResX: 640\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n";
    let dialog = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", without_styles, cx);
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srv3", target.to_string_lossy(), cx);
        });
        dialog
    });
    run(&dialog, cx);
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.question(), None);
        assert!(
            d.problem()
                .starts_with("Couldn’t export YouTube timed text:")
        );
    });
    cx.update(|cx| {
        let args = json!({ "path": target.to_string_lossy(), "format": "srv3" });
        assert!(CommandRegistry::dispatch_global(EXPORT_COMMAND_ID, &args, None, cx).is_err());
    });
    assert_eq!(
        fs::read_to_string(&target).expect("read target"),
        "the earlier export"
    );
}

#[gpui::test]
fn a_yes_to_replacing_a_file_counts_for_that_file_and_one_export(cx: &mut TestAppContext) {
    let dir = temp_dir("export-replace-consent");
    let [picked, other] = ["picked.ttml", "other.ttml"].map(|name| {
        let path = dir.join(name);
        fs::write(&path, "earlier").expect("write an earlier export");
        path
    });
    let read = |path: &Path| fs::read_to_string(path).expect("read an export");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx));
    let (panel, cx) = export_panel(cx);
    let dialog = shown_form(&panel, cx);
    dialog.update(cx, |d, cx| {
        d.choose("ttml", dir.join("new.ttml").to_string_lossy(), cx);
        d.set_language("not a language", cx);
    });

    dialog.update(cx, |d, cx| d.browse(cx));
    cx.simulate_new_path_selection(|_| Some(picked.clone()));
    cx.run_until_parked();
    dialog.update(cx, |d, cx| {
        assert_eq!(d.destination(), picked.to_string_lossy());
        assert_ne!(d.problem(), "");
        d.set_language("en", cx);
    });
    for path in [&other, &picked] {
        dialog.update(cx, |d, cx| {
            d.set_destination(path.to_string_lossy(), cx);
            assert_eq!(d.question(), None);
        });
        run(&dialog, cx);
        assert_eq!(
            dialog.read_with(cx, |d, _| d.question().map(|q| q.kind)),
            Some(ExportQuestionKind::ReplaceExisting)
        );
    }
    assert_eq!([read(&picked), read(&other)], ["earlier", "earlier"]);

    dialog.update(cx, |d, cx| d.browse(cx));
    cx.simulate_new_path_selection(|_| Some(picked.clone()));
    cx.run_until_parked();
    assert_ne!(read(&picked), "earlier");
    assert_eq!(read(&other), "earlier");
}

#[gpui::test]
fn an_export_holds_the_unfinished_line_and_saves_its_options_only_once_written(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("export-draft");
    let target = dir.join("episode.ytt");
    fs::write(&target, "earlier").expect("write an earlier export");
    let (dialog, session, line, before) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let line = session.read(cx).document().lines().next().unwrap().id;
        session.update(cx, |s, cx| {
            s.edit_draft_text(line, b"still typing".to_vec(), cx)
        });
        let before = session.read(cx).document().clone();
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srv3", target.to_string_lossy(), cx);
            d.toggle_srv3_karaoke(0, cx);
        });
        (dialog, session, line, before)
    });
    run(&dialog, cx);
    session.read_with(cx, |session, _| {
        assert!(srv3_style_options(session.document()).is_empty());
    });
    session.update(cx, |s, cx| {
        s.edit_draft_text(line, b"typed while it asked".to_vec(), cx)
    });
    answer(&dialog, "replace", cx);
    session.read_with(cx, |session, _| {
        assert_eq!(srv3_style_options(session.document()).len(), 1);
        assert_eq!(session.document().line(line), before.line(line));
        assert_eq!(
            session.draft_text(),
            Some(b"typed while it asked".as_slice())
        );
    });
    let written = fs::read_to_string(&target).expect("read the export");
    assert!(written.contains("typed while it asked"), "{written}");
}

#[gpui::test]
fn an_export_with_steps_writes_waiting_edits_and_the_next_save_names_the_filters(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("export-filters");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let (id, dialog, written) = cx.update(|cx| {
        let (id, _) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        env.workspace.update(cx, |ws, _| {
            ws.set_project_garbage_source(Rc::new(|document, _, _, cx| {
                export_filters_to_save(document, cx)
                    .map(|line| ProjectGarbageEdit {
                        key: b"Export Filters".to_vec(),
                        value: Some(line),
                    })
                    .into_iter()
                    .collect()
            }));
        });
        let written = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&written);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        session.update(cx, |session, _| {
            session.add_before_history_move_hook(Arc::new(move |_, _| {
                count.fetch_add(1, Ordering::Relaxed);
            }));
        });
        let dialog = export_form(&env, cx);
        (id, dialog, written)
    });
    let filters_in_save = |cx: &mut TestAppContext| {
        let plan = env
            .workspace
            .update(cx, |ws, cx| ws.prepare_save(id, None, None, cx));
        let edits = plan.expect("a save plan").project_garbage;
        edits.first().and_then(|edit| edit.value.clone())
    };
    let before_exports = written.load(Ordering::Relaxed);
    dialog.update(cx, |d, cx| {
        d.choose("srt", dir.join("plain.srt").to_string_lossy(), cx);
    });
    run(&dialog, cx);
    assert!(dialog.read_with(cx, |d, _| d.reported()));
    assert_eq!(written.load(Ordering::Relaxed), before_exports);

    dialog.update(cx, |d, cx| {
        d.choose("srt", dir.join("clean.srt").to_string_lossy(), cx);
        let steps = d.before_export_mut();
        steps.add_steps();
        let clean = steps
            .available
            .iter()
            .find(|step| step.aegisub_name == "Clean Tags")
            .map(|step| step.id.clone());
        let at = steps
            .steps
            .iter()
            .position(|step| Some(&step.id) == clean.as_ref());
        assert!(steps.set_on(at.expect("the Clean Tags step"), true));
    });
    assert_eq!(filters_in_save(cx), None);
    let before_steps = written.load(Ordering::Relaxed);
    run(&dialog, cx);
    assert!(dialog.read_with(cx, |d, _| d.reported()));
    assert_eq!(written.load(Ordering::Relaxed), before_steps + 1);
    assert_eq!(filters_in_save(cx), Some(b"Clean Tags".to_vec()));
}

fn only_the_third_line(cx: &App) -> Option<HashSet<LineId>> {
    let session = cx
        .global::<WorkspaceHandle>()
        .0
        .read(cx)
        .active_session_entity()?;
    let id = session.read(cx).document().lines().nth(2)?.id;
    Some(HashSet::from([id]))
}

#[gpui::test]
fn export_shown_writes_the_lines_the_grid_showed_of_that_file(cx: &mut TestAppContext) {
    let dir = temp_dir("export-shown");
    let out = dir.join("shown.srt");
    let dialog = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        cx.set_global(ShownLines(only_the_third_line));
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srt", out.to_string_lossy(), cx);
            d.set_line_scope(ExportLineScope::Shown, cx);
        });
        let one_line = K_SUBTITLES.split("Comment:").next().unwrap();
        open_ass_in_workspace(&env.workspace, &dir, "other.ass", one_line, cx);
        dialog
    });
    run(&dialog, cx);
    let text = fs::read_to_string(&out).expect("read export");
    assert!(text.contains("second"), "{text}");
    assert!(!text.contains("first") && !text.contains("third"), "{text}");
}

#[gpui::test]
fn ctrl_enter_exports_and_escape_keeps_the_file_there(cx: &mut TestAppContext) {
    let dir = temp_dir("export-keys");
    let out = dir.join("episode.srt");
    fs::write(&out, "theirs").expect("write another file");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx));
    let (panel, cx) = export_panel(cx);
    let form = shown_form(&panel, cx);
    let asks = |cx: &TestAppContext| form.read_with(cx, |form, _| form.question().is_some());

    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    assert!(asks(cx));
    cx.simulate_keystrokes("escape");
    assert!(!asks(cx));
    assert_eq!(fs::read_to_string(&out).expect("the file"), "theirs");

    cx.simulate_keystrokes("ctrl-enter");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("a key"),
    });
    cx.run_until_parked();
    assert!(!asks(cx), "Cancel has the keyboard");
    assert_eq!(fs::read_to_string(&out).expect("the file"), "theirs");
}

#[gpui::test]
fn each_tab_keeps_its_own_export_and_one_that_runs_goes_on_behind_another(cx: &mut TestAppContext) {
    let dir = temp_dir("export-tabs");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let (first, _) =
        cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "first.ass", K_SUBTITLES, cx));
    let (panel, cx) = export_panel(cx);
    let out = dir.join("chosen.vtt");
    let form = shown_form(&panel, cx);
    form.update(cx, |form, cx| {
        form.choose("vtt", out.to_string_lossy(), cx);
        form.set_line_scope(ExportLineScope::Selected, cx);
        form.set_line_scope(ExportLineScope::All, cx);
        form.run_export(cx);
        assert!(form.exporting() && !form.run_enabled());
    });
    let other = K_SUBTITLES.replace("second", "elsewhere");
    cx.update(|_, cx| open_ass_in_workspace(&env.workspace, &dir, "other.ass", &other, cx));
    cx.run_until_parked();
    let written = fs::read_to_string(&out).expect("the export of the first tab");
    assert!(written.contains("second") && !written.contains("elsewhere"));
    shown_form(&panel, cx).read_with(cx, |form, _| {
        assert_eq!(form.destination(), dir.join("other.srt").to_string_lossy());
        assert!(!form.reported());
    });

    cx.update(|_, cx| {
        env.workspace
            .update(cx, |workspace, cx| workspace.set_active(first, cx))
    });
    cx.run_until_parked();
    shown_form(&panel, cx).read_with(cx, |form, _| {
        assert_eq!(form.format(), ExportFormat::WebVtt);
        assert_eq!(form.destination(), out.to_string_lossy());
        assert!(form.reported());
    });
}

#[gpui::test]
fn a_stopped_export_writes_nothing_and_another_can_start(cx: &mut TestAppContext) {
    let dir = temp_dir("export-stop");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx));
    let [stopped, next] = ["stopped.srt", "next.srt"].map(|name| dir.join(name));
    let form = cx.update(|cx| export_form(&env, cx));
    form.update(cx, |d, cx| {
        d.choose("srt", stopped.to_string_lossy(), cx);
        d.run_export(cx);
        d.stop_export(cx);
        assert!(!d.exporting() && d.run_enabled());
        d.choose("srt", next.to_string_lossy(), cx);
        d.run_export(cx);
    });
    cx.run_until_parked();
    assert!(!stopped.exists() && next.exists());
}

#[gpui::test]
fn exporting_again_asks_only_when_the_file_changed_since(cx: &mut TestAppContext) {
    let dir = temp_dir("export-again");
    let out = dir.join("episode.srt");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx));
    let form = cx.update(|cx| export_form(&env, cx));
    for _ in 0..2 {
        run(&form, cx);
        form.read_with(cx, |form, _| {
            assert!(form.question().is_none() && form.reported());
        });
    }
    fs::write(&out, "edited by hand").expect("edit the export");
    run(&form, cx);
    assert!(form.read_with(cx, |form, _| form.question().is_some()));
    assert_eq!(fs::read_to_string(&out).expect("read"), "edited by hand");

    let other = cx.update(|cx| {
        open_ass_in_workspace(&env.workspace, &dir, "other.ass", K_SUBTITLES, cx);
        export_form(&env, cx)
    });
    let free = dir.join("free.srt");
    form.update(cx, |form, cx| {
        form.choose("srt", free.to_string_lossy(), cx)
    });
    run(&form, cx);
    other.update(cx, |form, cx| {
        form.choose("srt", free.to_string_lossy(), cx)
    });
    run(&other, cx);
    assert!(
        other.read_with(cx, |form, _| form.question().is_some()),
        "another document's export is kept"
    );
}

#[gpui::test]
fn a_document_saved_under_another_name_exports_beside_it(cx: &mut TestAppContext) {
    let dir = temp_dir("export-renamed");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let (id, _) =
        cx.update(|cx| open_ass_in_workspace(&env.workspace, &dir, "before.ass", K_SUBTITLES, cx));
    let form = cx.update(|cx| export_form(&env, cx));
    let renamed = dir.join("after.ass");
    env.workspace.update(cx, |workspace, cx| {
        let plan = workspace.prepare_save(id, Some(renamed.clone()), None, cx);
        let plan = plan.expect("a plan");
        let bytes = K_SUBTITLES.as_bytes().to_vec();
        let outcome = atomic_write(&plan.destination, &bytes, None).expect("save");
        let saved = SaveCompletion {
            permit: PermitId(1),
            document: plan.document,
            generation: plan.generation,
            content: plan.snapshot.content,
            destination: plan.destination,
            save_as: plan.save_as,
            outcome,
            written_bytes: Some(bytes),
            active_line: plan.active_line,
            layout: plan.layout,
        };
        assert!(workspace.apply_save_completion(saved, cx));
    });
    run(&form, cx);
    assert!(dir.join("after.srt").exists() && !dir.join("before.srt").exists());
}

#[gpui::test]
fn an_ass_export_opens_as_the_same_file_and_never_replaces_the_open_one(cx: &mut TestAppContext) {
    let dir = temp_dir("export-ass");
    let script = format!("{K_SUBTITLES}\n[Fonts]\nfontname: a_0.ttf\n!!!!\n");
    let own = dir.join("episode.ass");
    let (dialog, session, revision) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &script, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let line = session.read(cx).document().lines().next().unwrap().id;
        session.update(cx, |s, cx| {
            s.edit_draft_text(line, b"still typing".to_vec(), cx)
        });
        let revision = session.read(cx).session().revision();
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("ass", own.to_string_lossy(), cx);
        });
        (dialog, session, revision)
    });
    run(&dialog, cx);
    dialog.read_with(cx, |d, _| {
        assert_eq!(d.question(), None);
        assert!(d.problem().contains("File › Save"), "{}", d.problem());
    });
    cx.update(|cx| {
        let args = json!({ "path": own.to_string_lossy(), "format": "ass" });
        assert!(CommandRegistry::dispatch_global(EXPORT_COMMAND_ID, &args, None, cx).is_err());
    });
    assert_eq!(fs::read_to_string(&own).expect("the open file"), script);

    let exported = dir.join("copy.ass");
    dialog.update(cx, |d, cx| d.choose("ass", exported.to_string_lossy(), cx));
    run(&dialog, cx);
    assert!(dialog.read_with(cx, |d, _| d.report().nothing_lost));
    assert_eq!(
        fs::read_to_string(&exported).expect("the export"),
        script.replace("{\\i1}first{\\i0}", "still typing")
    );
    session.read_with(cx, |session, _| {
        assert_eq!(session.session().revision(), revision);
        assert_eq!(session.draft_text(), Some(b"still typing".as_slice()));
    });
}

#[gpui::test]
fn only_an_ass_export_goes_on_to_the_mux_window(cx: &mut TestAppContext) {
    let dir = temp_dir("export-mux");
    let muxed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&muxed);
    let env = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_SUBTITLES, cx);
        cx.default_global::<CommandRegistry>().register_handler(
            "GLOBAL_MUX_TO_MKV",
            move |args, _, _| {
                let file = args["subtitles"].as_str().expect("a file").to_owned();
                assert!(
                    Path::new(&file).exists(),
                    "opened before the file was written"
                );
                seen.lock().unwrap().push(file);
                Ok(json!({}))
            },
        );
        env
    });
    for (format, name) in [("srt", "out.srt"), ("ass", "out.ass")] {
        let dialog = cx.update(|cx| export_form(&env, cx));
        dialog.update(cx, |d, cx| {
            d.set_mux(true, cx);
            d.choose(format, dir.join(name).to_string_lossy(), cx);
        });
        run(&dialog, cx);
        assert!(dialog.read_with(cx, |d, _| d.reported()));
    }
    let expected = dir.join("out.ass").to_string_lossy().into_owned();
    assert_eq!(*muxed.lock().unwrap(), [expected]);
}

fn open_hss(workspace: &Entity<WorkspaceEntity>, path: PathBuf, text: &str, cx: &mut App) {
    fs::write(&path, text).expect("write the episode");
    let staged = StagedOpen {
        loaded: open_hss_file(text.as_bytes(), &path, None),
        path,
        file_bytes: text.as_bytes().to_vec(),
        replaces: None,
    };
    workspace.update(cx, |workspace, cx| {
        workspace
            .activate_staged(staged, cx)
            .expect("open the episode")
    });
}

#[gpui::test]
fn a_hss_starts_with_ass_and_keeps_its_last_format_apart_from_other_files(cx: &mut TestAppContext) {
    const PLAIN: &str = "HikariSub Source 1\n\n@aaaaaaaa 1 2\nstyle: Default\n> First\n";
    let dir = temp_dir("export-hss-format");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let mut starts_with = |name: &str, then: Option<&str>| {
        let form = cx.update(|cx| {
            if name.ends_with(".hss") {
                open_hss(&env.workspace, dir.join(name), PLAIN, cx);
            } else {
                open_ass_in_workspace(&env.workspace, &dir, name, K_SUBTITLES, cx);
            }
            export_form(&env, cx)
        });
        let format = form.read_with(cx, |form, _| form.format());
        if let Some(then) = then {
            let file = dir.join(format!("{name}.{then}"));
            form.update(cx, |form, cx| form.choose(then, file.to_string_lossy(), cx));
            run(&form, cx);
        }
        format
    };
    assert_eq!(starts_with("a.ass", Some("vtt")), ExportFormat::Srt);
    assert_eq!(starts_with("b.hss", Some("ttml")), ExportFormat::Ass);
    assert_eq!(starts_with("c.ass", Some("sbv")), ExportFormat::WebVtt);
    assert_eq!(starts_with("d.hss", None), ExportFormat::Ttml);
    assert_eq!(starts_with("e.ass", None), ExportFormat::Sbv);
}

#[gpui::test]
fn a_hss_export_is_compiled_and_writes_nothing_when_lines_are_missing(cx: &mut TestAppContext) {
    const OPENING: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial
srv3: glow - - - -

@bbbbbbbb 0 1
style: Sign
> Opening
";
    const EPISODE: &str = "HikariSub Source 1
language: ja
include: op.hss 0:10

[style Default]
font: 72 Arial

@aaaaaaaa 1 2
style: Default
> First

@cccccccc 3 4
style: Default
forced
> Second

@dddddddd 5 6
style: Default
sound
> Door
";
    let dir = temp_dir("export-hss");
    fs::write(dir.join("op.hss"), OPENING).expect("write the opening");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let open = |name: &str, text: &str, cx: &mut TestAppContext| {
        cx.update(|cx| open_hss(&env.workspace, dir.join(name), text, cx));
    };
    let export = |file: &str, format: &str, lines: &str, cx: &mut TestAppContext| {
        let path = dir.join(file);
        let args = json!({ "path": path.to_string_lossy(), "format": format, "lines": lines });
        let done = cx.update(|cx| {
            CommandRegistry::dispatch_global(EXPORT_COMMAND_ID, &args, None, cx).map(|_| ())
        });
        done.map(|()| fs::read_to_string(path).expect("the export"))
    };

    open("ep.hss", EPISODE, cx);
    cx.update(|cx| {
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let document = session.read(cx).document().clone();
        let mut lines = document.lines();
        let second = lines.find(|line| line.text == b"Second").unwrap().id;
        session.update(cx, |session, cx| {
            session.set_selection(Selection::single(second), cx);
        });
    });
    let selected = export("selected.srt", "srt", "selected", cx).expect("exports");
    assert!(selected.contains("Second") && !selected.contains("First"));
    let ass = export("all.ass", "ass", "all", cx).expect("exports");
    for wanted in ["0:00:10.00,0:00:11.00,Sign", "First", "HikariSub Source: "] {
        assert!(ass.contains(wanted), "{wanted:?} isn't in {ass}");
    }
    assert!(export("ep.hss", "srt", "all", cx).is_err());
    assert_eq!(fs::read_to_string(dir.join("ep.hss")).unwrap(), EPISODE);

    let dialog = cx.update(|cx| export_form(&env, cx));
    let saved = |name: &str| fs::read_to_string(dir.join(name)).unwrap_or_default();
    fs::write(dir.join("v.no-sdh.srt"), "theirs").expect("write another file");
    dialog.update(cx, |d, cx| {
        d.choose("srt", dir.join("v.srt").to_string_lossy(), cx);
        d.set_version(HssVersion::Everything, false, cx);
        assert!(!d.run_enabled());
        d.set_version(HssVersion::NoSoundLines, true, cx);
        d.set_version(HssVersion::ForcedOnly, true, cx);
    });
    run(&dialog, cx);
    assert!(!dir.join("v.forced.srt").exists());
    assert_eq!(saved("v.no-sdh.srt"), "theirs");
    answer(&dialog, "replace", cx);
    let (forced, no_sound) = (saved("v.forced.srt"), saved("v.no-sdh.srt"));
    assert!(forced.contains("Second") && !forced.contains("First"));
    assert!(no_sound.contains("First") && !no_sound.contains("Door"));
    assert!(!dir.join("v.srt").exists());
    let remembered = cx.update(|cx| {
        let settings = env.settings.read(cx);
        settings.list("export.choices", WindowId(0))
    });
    let for_other_files = remembered.iter().find(|row| row.starts_with('\t')).unwrap();
    for own in ["\"ja\"", "forced"] {
        assert!(!for_other_files.contains(own), "{for_other_files}");
    }

    let blocked = dir.join("w.forced.srt");
    fs::create_dir(&blocked).expect("block a name");
    let dialog = cx.update(|cx| export_form(&env, cx));
    dialog.update(cx, |d, cx| {
        d.choose("srt", dir.join("w.srt").to_string_lossy(), cx);
        d.set_version(HssVersion::Everything, true, cx);
        d.set_version(HssVersion::NoSoundLines, false, cx);
    });
    run(&dialog, cx);
    let problem = dialog.read_with(cx, |d, _| d.problem().to_owned());
    assert!(problem.contains("w.forced.srt"), "{problem}");
    assert!(!dialog.read_with(cx, |d, _| d.show_problems_visible()));
    assert!(!dir.join("w.srt").exists());
    fs::remove_dir(&blocked).expect("free the name");
    std::os::unix::fs::symlink(dir.join("gone/w.srt"), &blocked).expect("link to nothing");
    run(&dialog, cx);
    let failed = dialog.read_with(cx, |d, _| d.write_failed_text().to_owned());
    assert!(
        failed.contains("w.srt") && failed.contains("w.forced.srt"),
        "{failed}"
    );
    assert!(saved("w.srt").contains("First"));
    fs::remove_file(&blocked).expect("free the name");
    run(&dialog, cx);
    answer(&dialog, "replace", cx);
    assert!(saved("w.forced.srt").contains("Second"));

    std::os::unix::fs::symlink(dir.join("ep.hss"), dir.join("l.forced.srt")).expect("link");
    let dialog = cx.update(|cx| export_form(&env, cx));
    dialog.update(cx, |d, cx| {
        d.choose("srt", dir.join("l.srt").to_string_lossy(), cx);
    });
    run(&dialog, cx);
    answer(&dialog, "replace", cx);
    assert!(!dir.join("l.srt").exists());
    assert_eq!(saved("ep.hss"), EPISODE);

    let tagged = EPISODE.replace("> First", "> {\\b1}{\\i1}First");
    let gradient = "\n[effect eeeeeeee] gradient\nsource: aaaaaaaa\nmode: by-line\n\
        tag: 1c &H000000FF &H00FF0000\n";
    open("tagged.hss", &format!("{tagged}{gradient}"), cx);
    let made = export("made.ass", "ass", "all", cx).expect("exports");
    assert!(made.contains("}{\\i1}First"), "{made}");
    assert!(made.contains("HikariSub Source: "), "{made}");
    let cleaned = dir.join("cleaned.ass");
    let args = json!({
        "path": cleaned.to_string_lossy(), "format": "ass", "filters": ["Clean Tags"],
    });
    cx.update(|cx| {
        CommandRegistry::dispatch_global(EXPORT_COMMAND_ID, &args, None, cx).expect("exports")
    });
    let cleaned = saved("cleaned.ass");
    assert!(cleaned.contains("&\\i1}First"), "{cleaned}");
    assert!(!cleaned.contains("HikariSub Source: "), "{cleaned}");

    let graph = format!("{EPISODE}\n[graph gggggggg] Sparkles\nbody:\n  {{}}\n");
    open("graph.hss", &graph, cx);
    let unmade = dir.join("unmade.srt");
    let dialog = cx.update(|cx| {
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srt", unmade.to_string_lossy(), cx);
        });
        dialog
    });
    run(&dialog, cx);
    let problem = dialog.read_with(cx, |d, _| d.problem().to_owned());
    assert!(
        problem.contains("Row 22 of graph.hss: ") && !problem.ends_with("graph.hss: "),
        "{problem}"
    );
    assert!(dialog.read_with(cx, |d, _| d.show_problems_visible()));
    assert!(!unmade.exists());
}

#[gpui::test]
fn an_export_keeps_to_its_document_as_it_was_when_it_started(cx: &mut TestAppContext) {
    let dir = temp_dir("export-snapshot");
    let target = dir.join("episode.srt");
    let plain = K_SUBTITLES
        .split("Comment:")
        .next()
        .expect("one line")
        .replace("{\\i1}first{\\i0}", "first");
    let (dialog, workspace, id) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (id, _) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &plain, cx);
        let dialog = export_form(&env, cx);
        dialog.update(cx, |d, cx| {
            d.choose("srt", target.to_string_lossy(), cx);
        });
        (dialog, env.workspace, id)
    });
    dialog.update(cx, |d, cx| d.run_export(cx));
    cx.update(|cx| {
        let session = workspace.read(cx).session_entity(id).expect("open");
        session.update(cx, |session, cx| {
            let line = session.document().lines().next().expect("a line").id;
            session.edit_draft_text(line, b"changed since".to_vec(), cx);
            assert!(session.commit_draft(cx));
        });
    });
    cx.run_until_parked();
    let written = fs::read_to_string(&target).expect("read the export");
    assert!(
        written.contains("first") && !written.contains("changed"),
        "{written}"
    );

    let other = dir.join("closed.srt");
    dialog.update(cx, |d, cx| {
        d.choose("srt", other.to_string_lossy(), cx);
    });
    cx.update(|cx| {
        open_ass_in_workspace(&workspace, &dir, "other.ass", &plain, cx);
        workspace.update(cx, |workspace, cx| workspace.close(id, cx));
    });
    run(&dialog, cx);
    assert!(!other.exists(), "another tab's lines were written");
}
