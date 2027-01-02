#![forbid(unsafe_code)]

mod common;

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use common::{TestEnv, framed, open_ass_in_workspace, setup_env, temp_dir};
use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, WindowHandle, div,
};
use hikari_document::{DocumentId, LineId, Selection};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandRegistry, SearchHitsGlobal, ShellPreferences, StylePopoverRequest,
    ToastHandle, WorkspaceHandle, build_style_popover, style_drafts,
};
use hikari_subtitle::StyleValues;
use hikari_tools::find_replace::{
    FindAnswer, FindLines, FindReplaceSettings, FindScope, find_replace_options,
};
use hikari_tools::select_lines::SelectAction;
use hikari_tools::style_manager::{StyleMove, Tier, document_styles, move_document_styles};
use hikari_tools_ui::timing_assistant::postprocessor_run_settings;
use hikari_tools_ui::{
    Aspect, CopyTarget, EXPORT_COMMAND_ID, FIND_REPLACE_COMMAND_ID, FindReplacePanelView,
    OpenFoundFile, OpenedFound, ProblemsPanelView, RESAMPLE_COMMAND_ID, ResampleDialogView,
    SCRIPT_PROPERTIES_COMMAND_ID, SELECT_LINES_COMMAND_ID, STYLE_MANAGER_COMMAND_ID,
    ScriptPropertiesDialogView, SelectLinesPanel, ShownLines, StyleManagerView, StyleStep,
    select_lines_with_style,
};
use serde_json::{Value, json};

const K_EPISODE: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two
";

fn find_replace_panel(
    env: &TestEnv,
    cx: &mut Context<FindReplacePanelView>,
) -> FindReplacePanelView {
    FindReplacePanelView::new(
        env.workspace.clone(),
        env.settings.clone(),
        env.i18n.clone(),
        env.editor_focus.clone(),
        cx,
    )
}

fn style_manager(
    styles: PathBuf,
    env: &TestEnv,
    cx: &mut Context<StyleManagerView>,
) -> StyleManagerView {
    StyleManagerView::new(
        styles,
        env.workspace.clone(),
        env.settings.clone(),
        env.i18n.clone(),
        cx,
    )
}

#[cfg(unix)]
#[gpui::test]
fn folder_find_skips_symlink_loops_and_symlink_files(cx: &mut TestAppContext) {
    let dir = temp_dir("find-symlink-loop");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).expect("sub dir");
    std::fs::write(
        dir.join("real.ass"),
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,needle\n",
    )
    .expect("real file");
    let outside = temp_dir("find-symlink-outside");
    let secret = outside.join("outside.ass");
    std::fs::write(&secret, "needle outside\n").expect("outside file");
    std::os::unix::fs::symlink(&dir, sub.join("loop")).expect("dir loop symlink");
    std::os::unix::fs::symlink(&secret, dir.join("linked.ass")).expect("file symlink");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let panel = cx.new(|cx| find_replace_panel(&env, cx));
        panel.update(cx, |p, cx| {
            p.open_find(true, cx);
            p.set_find_text("needle", cx);
            p.set_replace_text("replaced", cx);
            p.set_scope(FindScope::Folder, cx);
            p.set_folder(&dir.to_string_lossy(), cx);
            p.set_filters("*.srt; *.ass", cx);
            p.set_subfolders(true, cx);
            p.find_all(cx);
            let match_rows: Vec<_> = p.results().iter().filter(|r| !r.header).collect();
            assert_eq!(match_rows.len(), 1, "only real.ass, once");
            p.replace_all(cx);
            assert!(p.busy(), "replacing in files asks first");
            p.answer(FindAnswer::Yes, cx);
        });
        assert_eq!(
            std::fs::read_to_string(dir.join("real.ass"))
                .expect("real file")
                .matches("replaced")
                .count(),
            1
        );
    });
    assert_eq!(
        std::fs::read_to_string(&secret).expect("outside untouched"),
        "needle outside\n"
    );
}

fn open_in_tests(path: PathBuf, _: WindowId, then: OpenedFound, cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    let content = std::fs::read_to_string(&path).expect("a found file");
    let dir = path.parent().expect("a folder");
    let name = path.file_name().expect("a name").to_string_lossy();
    let (document, _) = open_ass_in_workspace(&workspace, dir, &name, &content, cx);
    then(Some(document), cx);
}

#[gpui::test]
fn a_result_in_a_closed_file_opens_it_once_at_the_found_line(cx: &mut TestAppContext) {
    let dir = temp_dir("find-open-result");
    std::fs::write(dir.join("found.ass"), K_EPISODE).expect("found file");
    let (env, panel) = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        cx.set_global(OpenFoundFile(open_in_tests));
        let panel = cx.new(|cx| find_replace_panel(&env, cx));
        panel.update(cx, |p, cx| {
            p.set_find_text("two", cx);
            p.set_scope(FindScope::Folder, cx);
            p.set_folder(&dir.to_string_lossy(), cx);
            p.set_filters("*.ass", cx);
            p.find_all(cx);
        });
        (env, panel)
    });
    let row = panel.read_with(cx, |p, _| p.results().iter().position(|r| !r.header));
    let row = row.expect("a result");

    for _ in 0..2 {
        panel.update(cx, |p, cx| p.show_result(row, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!panel.read(cx).busy());
            let workspace = env.workspace.read(cx);
            assert_eq!(workspace.open_documents().len(), 1);
            let session = workspace.active_session(cx).expect("the found file");
            let active = session
                .selection()
                .active
                .and_then(|id| session.document().line(id));
            assert_eq!(active.map(|line| line.text.clone()), Some(b"two".to_vec()));
        });
    }
}

fn all_but_the_last_line(cx: &App) -> Option<HashSet<LineId>> {
    let session = cx
        .global::<WorkspaceHandle>()
        .0
        .read(cx)
        .active_session(cx)?;
    let mut lines: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
    lines.pop();
    Some(lines.into_iter().collect())
}

#[gpui::test]
fn replace_all_waits_for_the_style_question_and_skips_filtered_lines(cx: &mut TestAppContext) {
    let dir = temp_dir("find-style-question");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (document, _) =
            open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        cx.set_global(ShownLines(all_but_the_last_line));
        let texts = |cx: &App| -> Vec<Vec<u8>> {
            let session = env.workspace.read(cx).session(document, cx).expect("open");
            session
                .document()
                .lines()
                .map(|line| line.text.clone())
                .collect()
        };
        let panel = cx.new(|cx| find_replace_panel(&env, cx));
        panel.update(cx, |p, cx| {
            p.open_find(true, cx);
            p.set_find_text("o", cx);
            p.set_replace_text("0", cx);
            p.set_styles_filter("Default,Gone", cx);
            p.replace_all(cx);
            assert!(p.busy());
            p.find_next_again(cx);
        });
        assert_eq!(texts(cx), [b"one".to_vec(), b"two".to_vec()]);

        panel.update(cx, |p, cx| {
            p.answer(FindAnswer::Ok, cx);
            assert!(!p.busy());
            assert_eq!(p.settings().styles, b"Default");
        });
        assert_eq!(texts(cx), [b"0ne".to_vec(), b"two".to_vec()]);
    });
}

#[gpui::test]
fn replacing_in_open_documents_never_writes_the_reference(cx: &mut TestAppContext) {
    let dir = temp_dir("find-reference");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (reference, _) =
            open_ass_in_workspace(&env.workspace, &dir, "reference.ass", K_EPISODE, cx);
        let (edited, _) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        assert!(
            env.workspace
                .update(cx, |ws, cx| ws.set_tab_reference(reference, cx))
        );
        let first_text = |id, cx: &App| {
            let session = env.workspace.read(cx).session(id, cx).expect("open");
            session.document().lines().next().map(|l| l.text.clone())
        };
        let panel = cx.new(|cx| find_replace_panel(&env, cx));
        panel.update(cx, |p, cx| {
            p.open_find(true, cx);
            p.set_scope(FindScope::OpenDocuments, cx);
            p.set_find_text("one", cx);
            p.set_replace_text("1", cx);
            p.replace_all(cx);
        });
        assert_eq!(first_text(edited, cx), Some(b"1".to_vec()));
        assert_eq!(first_text(reference, cx), Some(b"one".to_vec()));

        panel.update(cx, |p, cx| {
            p.find_all(cx);
            assert!(p.results().iter().any(|r| r.document == Some(reference)));
            p.replace_checked(cx);
        });
        assert_eq!(first_text(reference, cx), Some(b"one".to_vec()));
        let session = env.workspace.read(cx).session(reference, cx).expect("open");
        assert!(session.is_protected());
    });
}

#[gpui::test]
fn marked_matches_follow_the_selection_only_when_the_search_does(cx: &mut TestAppContext) {
    let dir = temp_dir("find-marks");
    let env = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        env
    });
    let session = env
        .workspace
        .read_with(cx, |ws, _| ws.active_session_entity())
        .expect("the episode");
    let ids: Vec<LineId> = session.read_with(cx, |session, _| {
        session.document().lines().map(|line| line.id).collect()
    });
    let window = cx.add_window(|_, cx| find_replace_panel(&env, cx));
    let marked = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|cx| {
            let hits = cx.try_global::<SearchHitsGlobal>()?.0.clone()?;
            Some(hits.lines.clone())
        })
    };
    let select = |line, cx: &mut TestAppContext| {
        session.update(cx, |session, cx| {
            session.set_selection(Selection::single(line), cx);
        });
    };
    let change = |cx: &mut TestAppContext,
                  edit: &dyn Fn(
        &mut FindReplacePanelView,
        &mut gpui::Context<FindReplacePanelView>,
    )| {
        window
            .update(cx, |panel, _, cx| edit(panel, cx))
            .expect("the Find panel");
    };

    select(ids[1], cx);
    change(cx, &|panel, cx| {
        panel.set_find_text("one", cx);
        panel.set_lines(FindLines::Selected, cx);
    });
    assert_eq!(marked(cx), None);
    select(ids[0], cx);
    assert_eq!(marked(cx), Some([ids[0]].into()));
    change(cx, &|panel, cx| panel.set_lines(FindLines::All, cx));
    select(ids[1], cx);
    assert_eq!(marked(cx), Some([ids[0]].into()));
    change(cx, &|panel, cx| panel.set_find_text("", cx));
    assert_eq!(marked(cx), None);
}

#[gpui::test]
fn settings_changes_apply_live_across_tools_panels(cx: &mut TestAppContext) {
    let dir = temp_dir("tools-live-settings");
    let styles_dir = dir.join("styles");
    let reading_ass = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a . b . c . d . e . f . g . h . i . j .
";

    let (settings, doc_id, problems_panel, style_manager, find_panel) = cx.update(|cx| {
        let env = setup_env(cx, styles_dir.clone());
        let (doc_id, _) =
            open_ass_in_workspace(&env.workspace, &dir, "reading.ass", reading_ass, cx);

        env.settings.update(cx, |s, cx| {
            s.apply_batch(
                [
                    (ids::GRID_CPS_WARNING, SettingValue::Int(15)),
                    (ids::GRID_CPS_ERROR, SettingValue::Int(30)),
                    (ids::GRID_LINE_LENGTH, SettingValue::Int(20)),
                    (
                        ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS,
                        SettingValue::Bool(false),
                    ),
                    (
                        ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS,
                        SettingValue::Bool(false),
                    ),
                    (ids::PROBLEMS_READING, SettingValue::Bool(true)),
                    (
                        ids::STYLES_PREVIEW_TEXT,
                        SettingValue::Text("Initial".into()),
                    ),
                    (ids::FIND_STYLES, SettingValue::Text("Default".into())),
                    (
                        ids::FIND_RECENT_FINDS,
                        SettingValue::List(vec!["alpha".into()]),
                    ),
                    (
                        ids::FIND_RECENT_REPLACEMENTS,
                        SettingValue::List(vec!["beta".into()]),
                    ),
                    (
                        ids::FIND_IN_SUBS_RECENT_FILTERS,
                        SettingValue::List(vec!["*.ass".into()]),
                    ),
                    (
                        ids::FIND_IN_SUBS_RECENT_PATHS,
                        SettingValue::List(vec!["/tmp/subs".into()]),
                    ),
                ],
                cx,
            )
            .expect("seed settings");
        });

        let problems_panel = cx.new(|cx| {
            ProblemsPanelView::new(
                env.workspace.clone(),
                env.settings.clone(),
                env.i18n.clone(),
                env.problems.clone(),
                env.editor_focus.clone(),
                cx,
            )
        });
        problems_panel.update(cx, |p, cx| p.sync_sources(cx));

        let style_manager = cx.new(|cx| style_manager(styles_dir.clone(), &env, cx));

        let find_panel = cx.new(|cx| find_replace_panel(&env, cx));

        (
            env.settings,
            doc_id,
            problems_panel,
            style_manager,
            find_panel,
        )
    });
    cx.run_until_parked();

    cx.update(|cx| {
        assert!(problems_panel.read(cx).problems().of(doc_id.0).is_empty());
        assert_eq!(style_manager.read(cx).preview_text(), "Initial");
        assert_eq!(find_panel.read(cx).settings().styles, b"Default".to_vec());
        let recent = find_panel.read(cx).recent();
        assert_eq!(recent.finds, vec![b"alpha".to_vec()]);
        assert_eq!(recent.replacements, vec![b"beta".to_vec()]);
        assert_eq!(recent.filters, vec![b"*.ass".to_vec()]);
        assert_eq!(recent.paths, vec![b"/tmp/subs".to_vec()]);

        find_panel.update(cx, |p, cx| {
            p.set_find_text("live-query", cx);
            p.set_replace_text("live-repl", cx);
            p.set_styles_filter("InProgress", cx);
            p.set_scope(FindScope::OpenDocuments, cx);
        });
    });

    cx.update(|cx| {
        let encoded_opts = i64::from(find_replace_options(&FindReplaceSettings {
            match_case: true,
            regex: true,
            ..FindReplaceSettings::default()
        }));
        settings.update(cx, |s, cx| {
            s.apply_batch(
                [
                    (
                        ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS,
                        SettingValue::Bool(true),
                    ),
                    (
                        ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS,
                        SettingValue::Bool(true),
                    ),
                    (
                        ids::STYLES_PREVIEW_TEXT,
                        SettingValue::Text("Updated preview".into()),
                    ),
                    (ids::FIND_OPTIONS, SettingValue::Int(encoded_opts)),
                    (
                        ids::FIND_RECENT_FINDS,
                        SettingValue::List(vec!["gamma".into(), "alpha".into()]),
                    ),
                ],
                cx,
            )
            .expect("apply live updates");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let codes: Vec<String> = problems_panel
            .read(cx)
            .problems()
            .of(doc_id.0)
            .into_iter()
            .map(|h| h.problem.code)
            .collect();
        assert!(codes.iter().any(|c| c == "cps"));
        assert!(codes.iter().any(|c| c == "line-length"));

        assert_eq!(style_manager.read(cx).preview_text(), "Updated preview");

        let fp = find_panel.read(cx);
        assert!(fp.settings().match_case);
        assert!(fp.settings().regex);
        assert_eq!(fp.find_text(), "live-query");
        assert_eq!(fp.replace_text(), "live-repl");
        assert_eq!(fp.settings().styles, b"InProgress".to_vec());
        assert_eq!(fp.settings().scope, FindScope::OpenDocuments);
        assert_eq!(
            fp.recent().finds,
            vec![b"gamma".to_vec(), b"alpha".to_vec()]
        );
    });

    cx.update(|cx| {
        settings.update(cx, |s, cx| {
            s.set(ids::FIND_STYLES, "Dialogue", cx)
                .expect("update find styles");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        assert_eq!(find_panel.read(cx).settings().styles, b"Dialogue".to_vec());
        settings.update(cx, |s, cx| {
            s.set(ids::PROBLEMS_READING, false, cx)
                .expect("disable reading problems");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        assert!(problems_panel.read(cx).problems().of(doc_id.0).is_empty());
        find_panel.update(cx, |p, cx| {
            p.set_scope(FindScope::Document, cx);
            p.set_styles_filter("Default", cx);
            p.set_find_text("a . b", cx);
            p.find_all(cx);
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let saved_finds = settings.read(cx).list(ids::FIND_RECENT_FINDS, WindowId(0));
        assert_eq!(saved_finds.first().map(String::as_str), Some("a . b"));
        assert_eq!(
            settings.read(cx).text(ids::FIND_STYLES, WindowId(0)),
            "Default"
        );
    });
}

#[gpui::test]
fn command_registry_runs_search_replace_undo_and_export_with_symlink_refusal(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("cmd-search-export");
    let ass_script = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(320,40)}{\\i1}Line 0{\\i0} with some text
Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\pos(330,50)}Line 1 with some text
Dialogue: 0,0:00:03.00,0:00:04.00,MissingStyle,,0,0,0,,Line 2 plain
";

    let ass_out = dir.join("cleaned.ass");
    let srt_out = dir.join("plain.srt");
    let dir_target = dir.join("existing-dir");
    std::fs::create_dir_all(&dir_target).expect("create target dir");

    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (doc_id, _) = open_ass_in_workspace(&env.workspace, &dir, "sample.ass", ass_script, cx);
        let session_entity = env
            .workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("session entity");

        assert!(
            CommandRegistry::dispatch_global(FIND_REPLACE_COMMAND_ID, &Value::Null, None, cx)
                .is_err(),
            "no window here has a Find panel to open"
        );

        assert!(
            CommandRegistry::dispatch_global(
                FIND_REPLACE_COMMAND_ID,
                &json!({ "find": "" }),
                None,
                cx,
            )
            .is_err(),
            "empty find string must be rejected"
        );

        let rev_before = session_entity.read(cx).session().revision();
        let plain = CommandRegistry::dispatch_global(
            FIND_REPLACE_COMMAND_ID,
            &json!({ "find": "\\pos(", "regex": false, "include_comments": true }),
            None,
            cx,
        )
        .expect("plain search");
        assert_eq!(plain["matches"], json!(2));
        assert_eq!(plain["replaced"], json!(0));
        assert_eq!(session_entity.read(cx).session().revision(), rev_before);

        let regex_res = CommandRegistry::dispatch_global(
            FIND_REPLACE_COMMAND_ID,
            &json!({ "find": r"\{\\pos\([0-9]+,[0-9]+\)", "regex": true, "include_comments": true }),
            None,
            cx,
        )
        .expect("regex search");
        assert_eq!(regex_res["matches"], json!(2));

        let repl = CommandRegistry::dispatch_global(
            FIND_REPLACE_COMMAND_ID,
            &json!({
                "find": "\\pos(",
                "replace": "\\pos(0,",
                "regex": false,
                "replace_all": true,
                "include_comments": true
            }),
            None,
            cx,
        )
        .expect("replace all");
        assert_eq!(repl["replaced"], json!(2));
        assert!(session_entity.read(cx).session().revision() > rev_before);

        let undone = session_entity.update(cx, |doc, cx| doc.undo(cx));
        assert!(undone);
        let first_text = session_entity
            .read(cx)
            .document()
            .lines()
            .next()
            .expect("first line")
            .text
            .clone();
        assert!(
            String::from_utf8_lossy(&first_text).contains("\\pos(320,40)"),
            "undo must restore replaced text"
        );

        let exported_ass = CommandRegistry::dispatch_global(
            EXPORT_COMMAND_ID,
            &json!({
                "path": ass_out.to_string_lossy(),
                "format": "ass",
                "filters": ["Clean Tags", "Fix Styles"]
            }),
            None,
            cx,
        )
        .expect("export ass with filters");
        assert!(exported_ass["bytes"].as_u64().unwrap_or(0) > 0);
        assert_eq!(exported_ass["steps"].as_array().map(Vec::len), Some(2));
        let ass_bytes = std::fs::read_to_string(&ass_out).expect("read exported ass");
        assert!(!ass_bytes.contains("MissingStyle"));
        assert!(ass_bytes.contains("Default,,0,0,0,,Line 2 plain"));

        let exported_srt = CommandRegistry::dispatch_global(
            EXPORT_COMMAND_ID,
            &json!({
                "path": srt_out.to_string_lossy(),
                "format": "srt",
                "filters": []
            }),
            None,
            cx,
        )
        .expect("export srt");
        assert!(exported_srt["bytes"].as_u64().unwrap_or(0) > 0);
        let srt_bytes = std::fs::read_to_string(&srt_out).expect("read exported srt");
        assert!(srt_bytes.contains("00:00:01,000 --> 00:00:02,000"));

        assert!(
            CommandRegistry::dispatch_global(
                EXPORT_COMMAND_ID,
                &json!({ "path": "relative.srt", "format": "srt" }),
                None,
                cx,
            )
            .is_err(),
            "relative export path must be rejected"
        );
        assert!(
            CommandRegistry::dispatch_global(
                EXPORT_COMMAND_ID,
                &json!({ "path": dir_target.to_string_lossy(), "format": "srt" }),
                None,
                cx,
            )
            .is_err(),
            "directory export target must be rejected"
        );
        assert!(
            CommandRegistry::dispatch_global(
                EXPORT_COMMAND_ID,
                &json!({ "path": ass_out.to_string_lossy(), "format": "ass", "filters": ["NoSuchFilter"] }),
                None,
                cx,
            )
            .is_err(),
            "unknown export filter must be rejected"
        );

        #[cfg(unix)]
        {
            let victim = dir.join("victim.ass");
            std::fs::write(&victim, "untouched").expect("write victim");
            let link_dest = dir.join("export-link.ass");
            std::os::unix::fs::symlink(&victim, &link_dest).expect("create symlink");
            assert!(
                CommandRegistry::dispatch_global(
                    EXPORT_COMMAND_ID,
                    &json!({ "path": link_dest.to_string_lossy(), "format": "ass" }),
                    None,
                    cx,
                )
                .is_err(),
                "export must refuse symlink destination"
            );
            assert_eq!(
                std::fs::read_to_string(&victim).expect("read victim"),
                "untouched"
            );
        }
    });
}

fn two_style_script(main_size: &str) -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Main,Arial,{main_size},&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
         Style: Sign,Arial,30,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Main,,0,0,0,,One\n"
    )
}

#[gpui::test]
fn a_catalogue_style_reaches_every_open_file_and_leaves_same_named_ones(cx: &mut TestAppContext) {
    let dir = temp_dir("style-every-file");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let open = |name: &str, size: &str, cx: &mut gpui::App| {
            open_ass_in_workspace(&env.workspace, &dir, name, &two_style_script(size), cx).0
        };
        let first = open("first.ass", "48", cx);
        let view = cx.new(|cx| style_manager(dir.join("catalogues"), &env, cx));
        let second = open("second.ass", "20", cx);
        view.update(cx, |view, cx| {
            view.leave_for(
                StyleStep::CopyAcross {
                    to: CopyTarget::EveryFile,
                    row: Some(0),
                },
                window,
                cx,
            );
        });
        for document in [first, second] {
            let session = env.workspace.read(cx).session_entity(document);
            let styles = document_styles(session.expect("open").read(cx).session()).expect("ASS");
            let names: Vec<_> = styles.iter().map(|s| s.name.as_slice()).collect();
            assert_eq!(names, [&b"Main"[..], b"Sign", b"Default"]);
        }
        assert_eq!(view.read(cx).store_styles(), ["Default"]);
    });
}

#[gpui::test]
fn leaving_a_changed_style_waits_for_the_answer_and_touches_only_its_own_file(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("style-unsaved");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let cx = cx.add_empty_window();
    let choose = |store, row| StyleStep::Choose {
        store,
        rows: vec![row],
        name_focus: false,
    };
    let ways_out = [
        ("another style", choose(false, 1), (false, Some(1))),
        ("a catalogue style", choose(true, 0), (true, Some(0))),
        ("new", StyleStep::New { store: false }, (false, None)),
        (
            "duplicate",
            StyleStep::Duplicate {
                store: false,
                row: None,
            },
            (false, None),
        ),
        ("delete unused", StyleStep::DeleteUnused, (false, Some(0))),
        (
            "copy to the catalogue",
            StyleStep::CopyAcross {
                to: CopyTarget::Catalogue,
                row: None,
            },
            (true, Some(2)),
        ),
        (
            "another catalogue",
            StyleStep::ChooseCatalog {
                name: "Default".into(),
                tier: "mine".into(),
            },
            (false, Some(0)),
        ),
        (
            "a new catalogue",
            StyleStep::NewCatalogue {
                name: "Made".into(),
                tier: Tier::Mine,
            },
            (false, Some(0)),
        ),
        ("another file", StyleStep::FollowDocument, (false, Some(0))),
    ];
    for (way, step, arrives_at) in ways_out {
        for answer in ["apply", "discard", "cancel"] {
            let case = format!("{way}, {answer}");
            let size_of_main = |document, cx: &gpui::App| {
                let session = env.workspace.read(cx).session_entity(document);
                let session = session.expect("open document").read(cx);
                let styles = document_styles(session.session()).expect("ASS styles");
                String::from_utf8(styles[0].fontsize.clone()).expect("size")
            };
            cx.update(|window, cx| {
                let file = format!("{way}-{answer}.ass").replace(' ', "-");
                let edited =
                    open_ass_in_workspace(&env.workspace, &dir, &file, &two_style_script("48"), cx)
                        .0;
                let styles = dir.join(format!("styles-{way}-{answer}"));
                let view = cx.new(|cx| style_manager(styles, &env, cx));
                let other = view.update(cx, |view, cx| {
                    let copy_sign = StyleStep::CopyAcross {
                        to: CopyTarget::Catalogue,
                        row: Some(1),
                    };
                    view.leave_for(copy_sign, window, cx);
                    view.begin_edit(false, 0, cx).expect("style to edit");
                    view.editor_mut().draft.fontsize = b"60".to_vec();
                    if step == StyleStep::FollowDocument {
                        let name = format!("other-{answer}.ass");
                        let other = open_ass_in_workspace(
                            &env.workspace,
                            &dir,
                            &name,
                            &two_style_script("20"),
                            cx,
                        );
                        view.follow_active_document(window, cx);
                        Some(other.0)
                    } else {
                        view.leave_for(step.clone(), window, cx);
                        None
                    }
                });
                assert_eq!(
                    size_of_main(edited, cx),
                    "48",
                    "{case}: nothing before the answer"
                );
                view.update(cx, |view, cx| view.answer_unsaved(Some(answer), window, cx));

                let (applied, moved) = (answer == "apply", answer != "cancel");
                assert_eq!(
                    size_of_main(edited, cx),
                    if applied { "60" } else { "48" },
                    "{case}: the edited file"
                );
                if let Some(other) = other {
                    assert_eq!(size_of_main(other, cx), "20", "{case}: the other file");
                }
                let editor = view.read(cx).editor();
                let expected = if moved { arrives_at } else { (false, Some(0)) };
                assert_eq!(
                    (editor.in_store, editor.row),
                    expected,
                    "{case}: where it ends"
                );
                if !moved {
                    assert_eq!(editor.draft.fontsize, b"60", "{case}: the edit is kept");
                }
            });
        }
    }
}

#[gpui::test]
fn several_styles_change_together_and_keep_what_was_not_changed(cx: &mut TestAppContext) {
    let dir = temp_dir("style-several");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        let script = two_style_script("48").replace("Main", "Zebra");
        let file = open_ass_in_workspace(&env.workspace, &dir, "several.ass", &script, cx).0;
        let styles = |cx: &gpui::App| {
            let session = env.workspace.read(cx).session_entity(file).expect("open");
            let styles = document_styles(session.read(cx).session()).expect("ASS styles");
            let bytes = |b: &[u8]| String::from_utf8(b.to_vec()).expect("text");
            (styles.iter())
                .map(|s| (bytes(&s.name), bytes(&s.fontsize), bytes(&s.shadow)))
                .collect::<Vec<_>>()
        };
        let row = |name: &str, size: &str, shadow: &str| (name.into(), size.into(), shadow.into());
        let view = cx.new(|cx| style_manager(dir.join("own"), &env, cx));
        view.update(cx, |view, cx| {
            let both = StyleStep::Choose {
                store: false,
                rows: vec![0, 1],
                name_focus: false,
            };
            view.leave_for(both, window, cx);
            view.editor_mut().draft.shadow = b"7".to_vec();
            view.sort_by_name(false, window, cx);
            assert_eq!(view.editor().draft.name, b"Sign", "the new first style");
            assert_eq!(view.editor().draft.fontsize, b"30");
            view.leave_for(StyleStep::DeleteUnused, window, cx);
            view.answer_unsaved(Some("apply"), window, cx);
        });
        assert_eq!(styles(cx), [row("Zebra", "48", "7")]);
        env.workspace
            .read(cx)
            .session_entity(file)
            .expect("open")
            .update(cx, |session, cx| {
                session.undo(cx);
            });
        assert_eq!(
            styles(cx),
            [row("Sign", "30", "7"), row("Zebra", "48", "7")]
        );

        view.update(cx, |view, cx| {
            view.begin_edit(false, 1, cx).expect("Zebra");
            view.delete_selected(false, window, cx);
            assert_eq!(view.doc_selected(), [0]);
            assert_eq!(view.editor().draft.name, b"Sign", "the style that is left");
        });
    });
}

#[gpui::test]
fn a_deleted_catalogue_style_comes_back_after_the_manager_closed(cx: &mut TestAppContext) {
    let dir = temp_dir("style-catalogue-undo");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        open_ass_in_workspace(&env.workspace, &dir, "a.ass", &two_style_script("48"), cx);
        let manager = |cx: &mut App| cx.new(|cx| style_manager(dir.join("styles"), &env, cx));
        let view = manager(cx);
        view.update(cx, |view, cx| {
            let copy_main = StyleStep::CopyAcross {
                to: CopyTarget::Catalogue,
                row: Some(0),
            };
            view.leave_for(copy_main, window, cx);
            view.begin_edit(true, 0, cx).expect("Default");
            view.delete_selected(true, window, cx);
        });
        assert_eq!(view.read(cx).store_styles(), ["Main"]);
        drop(view);

        let toasts = cx.global::<ToastHandle>().0.clone();
        let notice = toasts.read(cx).toasts_in(WindowId(0)).last();
        let undo = notice.and_then(|notice| notice.actions[0].action.clone());
        undo.expect("an Undo button")(cx);
        let view = manager(cx);
        assert_eq!(view.read(cx).store_styles(), ["Default", "Main"]);

        cx.global_mut::<ShellPreferences>().toasts_enabled = false;
        view.update(cx, |view, cx| {
            view.begin_edit(true, 0, cx).expect("Default");
            view.delete_selected(true, window, cx);
            let message = "nothing goes for good before the answer";
            assert_eq!(view.store_styles(), ["Default", "Main"], "{message}");
        });
    });
}

struct PopoverHost(Option<AnyView>);

impl Render for PopoverHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

#[gpui::test]
fn the_line_style_popover_shows_a_change_before_it_keeps_it_as_one_step(cx: &mut TestAppContext) {
    let dir = temp_dir("style-popover");
    let env = cx.update(|cx| {
        gpui_component::init(cx);
        setup_env(cx, dir.join("styles"))
    });
    let (host, cx) = cx.add_window_view(|_, _| PopoverHost(None));
    let script = two_style_script("48");
    let open = |name: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| open_ass_in_workspace(&env.workspace, &dir, name, &script, cx).0)
    };
    let file = open("popover.ass", cx);
    let session = cx.update(|_, cx| env.workspace.read(cx).session_entity(file));
    let session = session.expect("open");
    let state = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let session = session.read(cx).session();
            let size = document_styles(session).expect("ASS")[0].fontsize.clone();
            (String::from_utf8(size).unwrap(), session.history_cursor())
        })
    };
    let drafts = |document: DocumentId, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let drafts = style_drafts(document, cx).iter();
            let sizes = drafts.map(|draft| String::from_utf8(draft.style.fontsize.clone()));
            sizes.collect::<Result<Vec<_>, _>>().unwrap()
        })
    };
    let type_size = |size: &str, cx: &mut VisualTestContext| {
        let closed = host.downgrade();
        let request = StylePopoverRequest {
            session: session.clone(),
            style: "Main".into(),
            anchor: None,
            on_close: Rc::new(move |cx| {
                let _ = closed.update(cx, |host, cx| {
                    host.0 = None;
                    cx.notify();
                });
            }),
        };
        let popover = cx.update(|window, cx| build_style_popover(request, window, cx));
        host.update(cx, |host, cx| {
            host.0 = Some(popover.expect("a popover"));
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("tab ctrl-a");
        cx.simulate_input(size);
        cx.run_until_parked();
    };
    let is_open = |cx: &mut VisualTestContext| host.read_with(cx, |host, _| host.0.is_some());
    let (_, start) = state(cx);

    type_size("60", cx);
    assert_eq!(drafts(file, cx), ["60"]);
    assert_eq!(state(cx), ("48".into(), start), "only shown so far");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(state(cx), ("60".into(), start + 1));
    assert!(!is_open(cx) && drafts(file, cx).is_empty());

    type_size("70", cx);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(state(cx), ("60".into(), start + 1));
    assert!(!is_open(cx) && drafts(file, cx).is_empty());

    type_size("x", cx);
    assert_eq!(drafts(file, cx), ["60"], "the picture keeps a usable size");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(is_open(cx), "a refused change keeps the form");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    type_size("80", cx);
    open("other.ass", cx);
    cx.run_until_parked();
    assert_eq!(state(cx), ("80".into(), start + 2), "kept in its own file");
    assert!(!is_open(cx) && drafts(file, cx).is_empty());
}

#[gpui::test]
fn styles_edited_together_are_drafts_only_while_the_manager_holds_them(cx: &mut TestAppContext) {
    let dir = temp_dir("style-drafts");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let cx = cx.add_empty_window();
    let script = two_style_script("48");
    let file =
        cx.update(|_, cx| open_ass_in_workspace(&env.workspace, &dir, "drafts.ass", &script, cx).0);
    let drafts = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let drafts = style_drafts(file, cx).iter();
            let drafts = drafts.map(|d| (d.style.fontsize.clone(), d.style.shadow.clone()));
            drafts.collect::<Vec<_>>()
        })
    };
    let edited = [
        (b"48".to_vec(), b"7".to_vec()),
        (b"30".to_vec(), b"7".to_vec()),
    ];
    let both = StyleStep::Choose {
        store: false,
        rows: vec![0, 1],
        name_focus: false,
    };
    let edit = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let view = cx.new(|cx| style_manager(dir.join("own"), &env, cx));
            view.update(cx, |view, cx| {
                view.follow_active_document(window, cx);
                view.leave_for(both.clone(), window, cx);
                view.editor_mut().draft.shadow = b"7".to_vec();
                cx.notify();
            });
            view
        })
    };

    let view = edit(cx);
    assert_eq!(drafts(cx), edited);
    view.update_in(cx, |view, window, cx| {
        view.leave_for(StyleStep::DeleteUnused, window, cx);
        view.answer_unsaved(Some("discard"), window, cx);
    });
    assert_eq!(drafts(cx), []);
    drop(view);

    let view = edit(cx);
    assert_eq!(drafts(cx).len(), 1, "Sign was unused");
    cx.update(|_, _| drop(view));
    cx.run_until_parked();
    assert_eq!(drafts(cx), [], "closed");
}

#[gpui::test]
fn the_open_manager_follows_changes_made_elsewhere(cx: &mut TestAppContext) {
    let dir = temp_dir("style-following");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let session = cx.update(|cx| {
        let script = two_style_script("48");
        open_ass_in_workspace(&env.workspace, &dir, "followed.ass", &script, cx);
        CommandRegistry::dispatch_global(STYLE_MANAGER_COMMAND_ID, &Value::Null, None, cx)
            .expect("open the Style manager");
        env.workspace
            .read(cx)
            .active_session_entity()
            .expect("open")
    });
    cx.run_until_parked();
    let manager = framed::<StyleManagerView>(cx);
    let sizes = |cx: &gpui::App| {
        let styles = document_styles(session.read(cx).session()).expect("ASS styles");
        let bytes = |b: &[u8]| String::from_utf8(b.to_vec()).expect("text");
        (styles.iter())
            .map(|s| (bytes(&s.name), bytes(&s.fontsize), bytes(&s.shadow)))
            .collect::<Vec<_>>()
    };
    let row = |name: &str, size: &str, shadow: &str| (name.into(), size.into(), shadow.into());
    let shadow = cx.update(|cx| sizes(cx)[0].2.clone());
    let edit = |cx: &mut TestAppContext, change: fn(&mut StyleValues), apply: bool| {
        manager
            .update(cx, |view, window, cx| {
                change(&mut view.editor_mut().draft);
                if apply {
                    view.leave_for(StyleStep::DeleteUnused, window, cx);
                    view.answer_unsaved(Some("apply"), window, cx);
                }
            })
            .expect("the manager is open");
        cx.run_until_parked();
    };
    let undo = |cx: &mut TestAppContext| {
        cx.update(|cx| session.update(cx, |session, cx| session.undo(cx)));
        cx.run_until_parked();
    };

    edit(cx, |main| main.fontsize = b"60".to_vec(), true);
    undo(cx);
    undo(cx);
    edit(cx, |main| main.shadow = b"7".to_vec(), false);
    let duplicate_sign = StyleStep::Duplicate {
        store: false,
        row: Some(1),
    };
    manager
        .update(cx, |view, window, cx| {
            view.leave_for(duplicate_sign, window, cx);
        })
        .expect("the manager is open");
    cx.update(|cx| {
        assert_eq!(sizes(cx)[0], row("Main", "48", &shadow), "undone");
        session.update(cx, |session, cx| {
            session
                .update_session(cx, |session| {
                    move_document_styles(session, vec![0], StyleMove::ToEnd)
                })
                .expect("moved elsewhere");
        });
    });
    cx.run_until_parked();
    manager
        .update(cx, |view, window, cx| {
            view.answer_unsaved(Some("apply"), window, cx);
            assert_eq!(view.editor().row, Some(1), "Main, where it is now");
            assert_eq!(view.editor().draft.shadow, b"7", "still to be applied");
        })
        .expect("the manager is open");
    edit(cx, |_| {}, true);
    cx.update(|cx| assert_eq!(sizes(cx), [row("Main", "48", "7")]));
}

#[gpui::test]
fn every_dialog_command_opens_one_window_and_brings_it_back(cx: &mut TestAppContext) {
    let dir = temp_dir("dialog-commands");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    cx.update(|cx| {
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        let select_lines = |cx: &App| {
            cx.global::<CommandRegistry>()
                .availability(SELECT_LINES_COMMAND_ID, cx)
        };
        let opened = session.read(cx).selection().clone();
        assert_eq!(select_lines(cx), CommandAvailability::Enabled);
        session.update(cx, |s, cx| s.set_selection(Selection::default(), cx));
        assert_ne!(select_lines(cx), CommandAvailability::Enabled);
        session.update(cx, |s, cx| s.set_selection(opened, cx));
    });
    for command in [
        EXPORT_COMMAND_ID,
        SCRIPT_PROPERTIES_COMMAND_ID,
        RESAMPLE_COMMAND_ID,
        STYLE_MANAGER_COMMAND_ID,
    ] {
        let before = cx.windows().len();
        for _ in 0..2 {
            cx.update(|cx| CommandRegistry::dispatch_global(command, &Value::Null, None, cx))
                .expect(command);
            cx.run_until_parked();
            assert_eq!(cx.windows().len(), before + 1, "{command}");
        }
    }
}

fn select_lines_panel(env: &TestEnv, cx: &mut TestAppContext) -> WindowHandle<SelectLinesPanel> {
    let (workspace, settings) = (env.workspace.clone(), env.settings.clone());
    let i18n = env.i18n.clone();
    let window = cx.add_window(|window, cx| {
        SelectLinesPanel::new(WindowId(0), workspace, settings, i18n, window, cx)
    });
    window
        .update(cx, |panel, window, cx| panel.open(window, cx))
        .expect("the Select lines panel");
    cx.run_until_parked();
    window
}

#[gpui::test]
fn a_removing_choice_is_undone_from_its_notice_and_never_still_chosen_later(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir("select-lines-undo");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let sessions = cx.update(|cx| {
        ["a.ass", "b.ass"].map(|name| {
            let (id, _) = open_ass_in_workspace(&env.workspace, &dir, name, K_EPISODE, cx);
            env.workspace.read(cx).session_entity(id).expect("open")
        })
    });
    let lines = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            sessions
                .each_ref()
                .map(|s| s.read(cx).document().lines().count())
        })
    };
    let window = select_lines_panel(&env, cx);
    window
        .update(cx, |panel, window, cx| {
            panel.set_find_text("one", window, cx);
            panel.set_action(SelectAction::Delete, cx);
            panel.run_in_all_tabs(cx);
        })
        .expect("delete in all tabs");
    assert_eq!(lines(cx), [1, 1]);

    let undo = cx.update(|cx| {
        let toasts = cx.global::<ToastHandle>().0.read(cx);
        let notice = toasts.toasts_in(WindowId(0)).last().expect("a notice");
        notice.actions[0].action.clone().expect("Undo")
    });
    cx.update(|cx| undo(cx));
    assert_eq!(lines(cx), [2, 2]);

    window
        .update(cx, |panel, window, cx| {
            panel.open(window, cx);
            assert_eq!(panel.action(), SelectAction::None);
        })
        .expect("open it again");
    let later = select_lines_panel(&env, cx);
    let chosen = later.update(cx, |panel, _, _| panel.action());
    assert_eq!(chosen.expect("a new panel"), SelectAction::None);
}

#[gpui::test]
fn select_lines_cuts_once_and_only_lines_the_grid_shows(cx: &mut TestAppContext) {
    let dir = temp_dir("select-lines-shown");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let episode = K_EPISODE
        .replace(",one", ",Ähre one")
        .replace(",two", ",ÄHRE two");
    cx.update(|cx| {
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &episode, cx);
        cx.set_global(ShownLines(|cx| {
            let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
            let session = workspace.active_session_entity()?;
            let second = session.read(cx).document().lines().nth(1)?.id;
            Some([second].into())
        }));
    });
    let window = select_lines_panel(&env, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input("ähre");
    window
        .update(&mut cx, |view, _, cx| {
            view.set_action(SelectAction::Cut, cx)
        })
        .expect("choose Cut");
    cx.simulate_keystrokes("enter");

    let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
    assert!(clipboard.is_some_and(|text| text.contains("ÄHRE two")));
    let texts = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let session = env.workspace.read(cx).active_session_entity().unwrap();
            let lines = session.read(cx).document().lines();
            lines.map(|line| line.text.clone()).collect::<Vec<_>>()
        })
    };
    assert_eq!(texts(&mut cx), ["Ähre one".as_bytes()]);

    cx.update(|_, cx| {
        let session = env.workspace.read(cx).active_session_entity().unwrap();
        assert!(session.update(cx, |session, cx| session.undo(cx)));
        env.settings.update(cx, |s, cx| {
            s.set(ids::GRID_IGNORE_FILTERING, SettingValue::Bool(true), cx)
        })
    })
    .expect("ignore filtering");
    cx.simulate_keystrokes("enter");
    assert_eq!(texts(&mut cx), [b""], "one empty line stays");
}

#[gpui::test]
fn lines_with_a_style_leave_out_the_ones_the_grid_hides(cx: &mut TestAppContext) {
    let dir = temp_dir("style-lines-shown");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (document, _) =
            open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        cx.set_global(ShownLines(|cx| {
            let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
            let session = workspace.active_session_entity()?;
            let second = session.read(cx).document().lines().nth(1)?.id;
            Some([second].into())
        }));
        let selected_rows = |cx: &mut App| {
            select_lines_with_style(document, b"Default", cx);
            let session = env.workspace.read(cx).session_entity(document).unwrap();
            let session = session.read(cx);
            let selected = &session.selection().selected;
            let lines = session.document().lines().enumerate();
            lines
                .filter(|(_, line)| selected.contains(&line.id))
                .map(|(row, _)| row)
                .collect::<Vec<_>>()
        };
        assert_eq!(selected_rows(cx), [1]);
        env.settings
            .update(cx, |s, cx| {
                s.set(ids::GRID_IGNORE_FILTERING, SettingValue::Bool(true), cx)
            })
            .expect("ignore filtering");
        assert_eq!(selected_rows(cx), [0, 1]);
    });
}

#[gpui::test]
fn resample_keeps_cropping_when_the_target_changes(cx: &mut TestAppContext) {
    let dir = temp_dir("resample-crop");
    let episode = format!("[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n\n{K_EPISODE}");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &episode, cx);
        CommandRegistry::dispatch_global(RESAMPLE_COMMAND_ID, &Value::Null, None, cx)
            .expect("open Resample");
    });
    cx.run_until_parked();
    let window = framed::<ResampleDialogView>(cx);
    window
        .update(cx, |view, window, cx| {
            view.set_target_resolution(1280, 1080, window, cx);
            view.set_aspect(Aspect::Crop, window, cx);
        })
        .expect("choose Crop");
    cx.run_until_parked();
    window
        .update(cx, |view, window, cx| {
            view.set_target_resolution(640, 1080, window, cx);
        })
        .expect("a narrower target");
    cx.run_until_parked();
    let (aspect, edges) = window
        .update(cx, |view, _, _| (view.aspect(), view.edges()))
        .expect("read the dialog");
    assert_eq!(aspect, Aspect::Crop);
    assert_eq!((edges.left, edges.right), (-640, -640));
}

#[gpui::test]
fn select_in_all_tabs_never_changes_the_reference(cx: &mut TestAppContext) {
    let dir = temp_dir("select-lines-reference");
    let env = cx.update(|cx| setup_env(cx, dir.join("styles")));
    let (reference, edited) = cx.update(|cx| {
        let (reference, _) =
            open_ass_in_workspace(&env.workspace, &dir, "reference.ass", K_EPISODE, cx);
        let (edited, _) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        assert!(
            env.workspace
                .update(cx, |ws, cx| ws.set_tab_reference(reference, cx))
        );
        (reference, edited)
    });
    let window = select_lines_panel(&env, cx);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.simulate_input("one");
    let run = |action, cx: &mut VisualTestContext| {
        window
            .update(cx, |view, _, cx| {
                view.set_action(action, cx);
                view.run_in_all_tabs(cx);
            })
            .expect("select in all tabs");
        cx.update(|_, cx| {
            [reference, edited].map(|id| {
                let session = env.workspace.read(cx).session_entity(id).unwrap();
                let session = session.read(cx);
                (session.document().lines().count(), session.is_dirty())
            })
        })
    };
    assert_eq!(run(SelectAction::Delete, &mut cx), [(2, false), (1, true)]);

    cx.update(|_, cx| {
        env.workspace.update(cx, |ws, cx| ws.close_reference(cx));
    });
    assert_eq!(run(SelectAction::Cut, &mut cx), [(1, true), (1, true)]);
    let cut = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(cut.is_some_and(|rows| rows.contains("one")));
}

#[gpui::test]
fn script_properties_keep_the_edits_a_locked_document_refuses(cx: &mut TestAppContext) {
    let dir = temp_dir("script-properties-locked");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let (id, _) = open_ass_in_workspace(&env.workspace, &dir, "episode.ass", K_EPISODE, cx);
        let session = env.workspace.read(cx).session_entity(id).expect("open");
        let lock = |locked, cx: &mut App| {
            session.update(cx, |session, cx| {
                session.update_session(cx, |session| session.set_read_only(locked));
            });
        };
        let dialog = cx.new(|cx| {
            ScriptPropertiesDialogView::new(env.workspace.clone(), env.settings.clone(), cx)
        });
        dialog.update(cx, |dialog, cx| {
            assert!(dialog.open_for_active_document(cx));
            dialog.set_title("Episode 1", cx);
        });
        lock(true, cx);
        assert!(!dialog.update(cx, |dialog, cx| dialog.accept(cx)));
        assert!(dialog.read(cx).is_visible());
        lock(false, cx);
        assert!(dialog.update(cx, |dialog, cx| dialog.accept(cx)));
        let title = session.read(cx).document().script_info(b"Title");
        assert_eq!(title, Some(b"Episode 1".as_slice()));
    });
}

#[gpui::test]
fn the_timing_assistant_starts_from_the_lines_chosen_in_shift_times(cx: &mut TestAppContext) {
    let dir = temp_dir("timing-assistant-lines");
    cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        let filter = |cx: &App| {
            let settings = postprocessor_run_settings(cx);
            (settings.which_lines, settings.styles)
        };
        env.settings.update(cx, |settings, cx| {
            settings
                .set(ids::SHIFT_TIMES_WHICH_LINES, 5_i64, cx)
                .unwrap();
            settings
                .set(ids::SHIFT_TIMES_STYLES, "Default", cx)
                .unwrap();
        });
        assert_eq!(filter(cx), (5, b"Default".to_vec()));
        env.settings.update(cx, |settings, cx| {
            settings
                .set(ids::POSTPROCESSOR_WHICH_LINES, 0_i64, cx)
                .unwrap();
        });
        assert_eq!(filter(cx), (0, Vec::new()));
    });
}

#[gpui::test]
fn qc_notes_mark_grid_lines_while_the_panel_is_closed(cx: &mut TestAppContext) {
    let dir = temp_dir("qc-grid-marks");
    let content = format!(
        "[Script Info]\nHikari QC 1: 0:00:01.50,Timing,open,late\\Nby 3\nHikari QC 2: 0:00:03.00,Typo,done,teh\n\n{K_EPISODE}"
    );
    let env = cx.update(|cx| {
        let env = setup_env(cx, dir.join("styles"));
        open_ass_in_workspace(&env.workspace, &dir, "episode.ass", &content, cx);
        env
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let session = env
            .workspace
            .read(cx)
            .active_session_entity()
            .expect("open document");
        let lines: Vec<_> = session.read(cx).document().lines().map(|l| l.id).collect();
        let marks = env.problems.read(cx).qc_marks().clone();
        assert_eq!(marks.notes[&lines[0]], ["0:00:01.50 Timing: late by 3"]);
        assert_eq!(marks.notes[&lines[1]], ["0:00:03 Typo: teh"]);
        assert_eq!(marks.current, None);

        let next = CommandRegistry::dispatch_global(
            hikari_tools_ui::problems_panel::NEXT_QC_NOTE_COMMAND_ID,
            &Value::Null,
            None,
            cx,
        );
        assert_eq!(next.expect("next note")["moved"], json!(true));
        assert_eq!(env.problems.read(cx).qc_marks().current, Some(lines[0]));

        env.settings.update(cx, |settings, cx| {
            settings
                .apply_batch([(ids::QC_NOTES_HIDE_DONE, SettingValue::Bool(true))], cx)
                .expect("hide done notes");
        });
    });
    cx.run_until_parked();

    cx.update(|cx| {
        let marks = env.problems.read(cx).qc_marks();
        assert_eq!(marks.notes.len(), 1);
    });
}
