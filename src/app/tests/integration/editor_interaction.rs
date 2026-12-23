#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use hikari_ass::{encode_ass, with_generator_comment};
use hikari_document::{
    ACTIVE_LINE_KEY, ChangeState, Document, DocumentId, LAYOUT_KEY, PermitId, SaveCompletion,
    SavePlan, Selection, SubtitleFormat, WriteOutcome, atomic_write, load_ass_file_sync,
};
use hikari_editor::{EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_panel_grid::GridPanelView;
use hikari_seams::ServiceRegistry;
use hikari_settings::{Defaults, SettingValue, WindowId, ids};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, ProblemsEntity, ProblemsHandle,
    ServiceRegistryGlobal, SettingsEntity, SettingsHandle, SharedSessionEntity,
    SharedSessionHandle, TypingStep, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
    step_typing,
};

const EPISODE_ASS: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second
";

const GENERATOR_URL: &[u8] = b"https://hikarisub.org/";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-editor-interaction-{}-{}-{}",
            std::process::id(),
            tag,
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct WorkspaceHost {
    grid_panel: Entity<GridPanelView>,
    editor: Entity<EditorPanel>,
}

impl Render for WorkspaceHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.grid_panel.clone())
            .child(self.editor.clone())
    }
}

fn install_app_globals(cx: &mut App) {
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
    let problems = cx.new(|_| ProblemsEntity::new());
    cx.set_global(ProblemsHandle(problems));
    let overlay = cx.new(|_| InlineOverlayHost::new());
    cx.set_global(InlineOverlayHandle(overlay));
}

fn mount_grid_and_editor<'a>(
    cx: &'a mut TestAppContext,
    path: &Path,
    generator_version: Option<&[u8]>,
) -> (
    DocumentId,
    Entity<WorkspaceHost>,
    Entity<GridPanelView>,
    Entity<EditorPanel>,
    &'a mut VisualTestContext,
) {
    let mut doc_id = DocumentId(0);
    cx.update(|cx| {
        install_app_globals(cx);
        let staged = load_ass_file_sync(path, None).expect("stage fixture file");
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        doc_id = ws.update(cx, |w, cx| {
            w.set_generator_version(generator_version.map(|v| v.to_vec()));
            w.activate_staged(staged, cx).expect("activate staged")
        });
        if let Some(session) = ws.read(cx).session_entity(doc_id) {
            let first_id = session
                .read(cx)
                .session()
                .document()
                .lines()
                .next()
                .map(|line| line.id);
            if let Some(id) = first_id {
                session.update(cx, |s, cx| {
                    s.set_selection(Selection::single(id), cx);
                });
            }
        }
    });
    cx.run_until_parked();

    let (root, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        let editor = cx.new(|cx| EditorPanel::new(i18n.clone(), window, cx));
        WorkspaceHost { grid_panel, editor }
    });
    let (grid_panel, editor) = vcx.update(|_, cx| {
        let host = root.read(cx);
        (host.grid_panel.clone(), host.editor.clone())
    });
    (doc_id, root, grid_panel, editor, vcx)
}

fn encode_save_plan(plan: &SavePlan) -> Vec<u8> {
    let mut bytes = if plan.snapshot.parts.format == SubtitleFormat::Ass
        && (plan.active_line.is_some() || plan.layout.is_some())
    {
        let mut doc = Document::new(plan.snapshot.parts.clone());
        if let Some(ref row) = plan.active_line {
            doc.set_script_info(ACTIVE_LINE_KEY, row.clone());
            doc.set_project_garbage(ACTIVE_LINE_KEY, row.clone());
        }
        if let Some(ref layout) = plan.layout {
            doc.set_hikari_property(LAYOUT_KEY, layout.clone());
        }
        encode_ass(doc.parts(), plan.options)
    } else {
        encode_ass(&plan.snapshot.parts, plan.options)
    };
    if plan.snapshot.parts.format == SubtitleFormat::Ass
        && let Some(ref version) = plan.generator_version
        && !version.is_empty()
    {
        let mut generator =
            Vec::with_capacity(b"Script generated by HikariSub v".len() + version.len());
        generator.extend_from_slice(b"Script generated by HikariSub v");
        generator.extend_from_slice(version);
        bytes = with_generator_comment(bytes, &generator, GENERATOR_URL);
    }
    bytes
}

fn save_document_sync(
    vcx: &mut VisualTestContext,
    doc_id: DocumentId,
    layout: Option<Vec<u8>>,
) -> WriteOutcome {
    let plan = vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        ws.update(cx, |w, cx| {
            w.prepare_save(doc_id, None, layout, cx)
                .expect("prepare save")
        })
    });
    let bytes = encode_save_plan(&plan);
    let outcome = atomic_write(&plan.destination, &bytes, None).expect("atomic write");
    let completion = SaveCompletion {
        permit: PermitId(1),
        document: plan.document,
        generation: plan.generation,
        content: plan.snapshot.content,
        destination: plan.destination,
        save_as: plan.save_as,
        outcome,
        written_bytes: Some(bytes),
        previous_bytes: None,
        active_line: plan.active_line,
        layout: plan.layout,
        error: None,
    };
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        ws.update(cx, |w, cx| w.apply_save_completion(completion, cx));
    });
    vcx.run_until_parked();
    outcome
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[gpui::test]
fn grid_activation_shows_the_line_in_the_editor(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("grid-activation");
    let path = dir.path().join("episode.ass");
    fs::write(&path, EPISODE_ASS).expect("write episode");

    let (_doc_id, _root, grid_panel, editor, vcx) = mount_grid_and_editor(cx, &path, None);
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let ed = editor.read(cx);
        assert_eq!(ed.original_input().read(cx).content(), "first");
        assert_eq!(ed.state().start_text(), "0:00:01.00");
        assert!(!ed.original_input().read(cx).is_read_only());
    });

    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert_eq!(
            editor.read(cx).original_input().read(cx).content(),
            "second"
        );
    });
}

#[gpui::test]
fn draft_lines_show_live_in_the_grid(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("draft-live");
    let path = dir.path().join("draft.ass");
    fs::write(&path, EPISODE_ASS).expect("write draft fixture");

    let (doc_id, _root, grid_panel, editor, vcx) = mount_grid_and_editor(cx, &path, None);
    vcx.run_until_parked();

    let (text_col, steps, revision) = vcx.update(|_, cx| {
        let grid = grid_panel.read(cx).grid().read(cx);
        let col = grid.text_column().expect("text column");
        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = ws.active_session(cx).expect("active session");
        assert_eq!(editor.read(cx).original_input().read(cx).content(), "first");
        (col, session.history_size(), session.revision())
    });

    vcx.update(|window, cx| {
        let input = editor.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(5, 5, Some(window), cx);
            view.replace_text_in_range(None, "!", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let grid = grid_panel.read(cx).grid().read(cx);
        assert_eq!(grid.cell_text(0, text_col), "first!");
        assert!(grid.model.is_draft_row(0));
    });

    vcx.update(|window, cx| {
        let input = editor.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.replace_text_in_range(None, "?", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let grid = grid_panel.read(cx).grid().read(cx);
        assert_eq!(grid.cell_text(0, text_col), "first!?");
        assert!(grid.model.is_draft_row(0));
        assert!(!grid.model.is_draft_row(1));
        assert_eq!(grid.cell_text(1, text_col), "second");

        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = ws.active_session(cx).expect("active session");
        assert_eq!(session.history_size(), steps);
        assert_eq!(session.revision(), revision);
        let line0 = session.document().lines().next().expect("line 0");
        assert_eq!(line0.text.as_slice(), b"first");
        assert_eq!(session.change_state(line0), ChangeState::Unchanged);
    });

    let mut typing_steps = |step: TypingStep| {
        let shown = [(); 2].map(|()| {
            vcx.update(|window, cx| {
                let ws = cx.global::<WorkspaceHandle>().0.read(cx);
                let session = ws.active_session_entity().expect("active session");
                assert!(step_typing(&session, step, window, cx));
            });
            vcx.run_until_parked();
            vcx.update(|_, cx| editor.read(cx).state().text().to_owned())
        });
        let size = vcx.update(|window, cx| {
            let ws = cx.global::<WorkspaceHandle>().0.read(cx);
            let session = ws.active_session_entity().expect("active session");
            assert!(!step_typing(&session, step, window, cx));
            session.read(cx).session().history_size()
        });
        assert_eq!(size, steps);
        shown
    };
    assert_eq!(typing_steps(TypingStep::Undo), ["first!", "first"]);
    assert_eq!(typing_steps(TypingStep::Redo), ["first!", "first!?"]);

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert_eq!(editor.read(cx).state().text(), "first");
        let grid = grid_panel.read(cx).grid().read(cx);
        assert!(!grid.model.is_draft_row(0));
        assert_eq!(grid.cell_text(0, text_col), "first");
        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = ws.active_session(cx).expect("active session");
        assert_eq!(session.history_size(), steps);
    });

    vcx.update(|window, cx| {
        let input = editor.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(5, 5, Some(window), cx);
            view.replace_text_in_range(None, "!", window, cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(grid_panel.read(cx).grid().read(cx).model.is_draft_row(0));
    });

    let outcome = save_document_sync(vcx, doc_id, None);
    assert!(outcome.published());

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = ws.active_session(cx).expect("active session");
        assert_eq!(session.history_size(), steps + 1);
        let line0 = session.document().lines().next().expect("line 0");
        assert_eq!(line0.text.as_slice(), b"first!");
        assert_eq!(session.change_state(line0), ChangeState::Saved);

        let grid = grid_panel.read(cx).grid().read(cx);
        assert!(!grid.model.is_draft_row(0));
        assert_eq!(grid.cell_text(0, text_col), "first!");
    });
}

fn replace_in_line(
    editor: &Entity<EditorPanel>,
    range: std::ops::Range<usize>,
    text: &str,
    vcx: &mut VisualTestContext,
) {
    vcx.update(|window, cx| {
        let input = editor.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            view.select_utf16(range.start, range.end, Some(window), cx);
            view.replace_text_in_range(None, text, window, cx);
        });
    });
    vcx.run_until_parked();
}

fn step_in_line(
    editor: &Entity<EditorPanel>,
    step: TypingStep,
    vcx: &mut VisualTestContext,
) -> bool {
    let stepped = vcx.update(|window, cx| {
        editor.update(cx, |editor, cx| match step {
            TypingStep::Undo => editor.undo_in_editor(window, cx),
            TypingStep::Redo => editor.redo_in_editor(window, cx),
        })
    });
    vcx.run_until_parked();
    stepped
}

fn first_line_and_draft(id: DocumentId, vcx: &mut VisualTestContext) -> (String, Option<String>) {
    vcx.update(|_, cx| {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = workspace.session_entity(id).expect("session").read(cx);
        let line = session.document().lines().next().expect("line 1");
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("text");
        (text(&line.text), session.draft_text().map(text))
    })
}

#[gpui::test]
fn undo_with_hidden_tags_puts_the_tags_back_where_they_were(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("hidden-tags");
    let path = dir.path().join("tags.ass");
    let line = "{\\i1}Foo{\\i0} bar";
    fs::write(&path, EPISODE_ASS.replace("first", line)).expect("write fixture");
    let (id, _root, _grid, editor, vcx) = mount_grid_and_editor(cx, &path, None);
    vcx.update(|_, cx| {
        let settings = cx.global::<SettingsHandle>().0.clone();
        settings.update(cx, |settings, cx| {
            settings
                .set(ids::EDITOR_HIDE_TAGS, SettingValue::Bool(true), cx)
                .expect("hide tags");
        });
    });
    vcx.run_until_parked();

    replace_in_line(&editor, 7..7, "x", vcx);
    replace_in_line(&editor, 0..8, "", vcx);
    let shown = vcx.update(|_, cx| editor.read(cx).state().text().to_owned());
    assert_eq!(shown, "");
    assert!(step_in_line(&editor, TypingStep::Undo, vcx));
    let typed = Some(format!("{line}x"));
    assert_eq!(first_line_and_draft(id, vcx), (line.to_owned(), typed));
    assert!(step_in_line(&editor, TypingStep::Undo, vcx));
    assert_eq!(first_line_and_draft(id, vcx), (line.to_owned(), None));
}

#[gpui::test]
fn redo_never_writes_one_files_typing_into_another(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("two-files");
    let [a, b] = ["a.ass", "b.ass"].map(|name| dir.path().join(name));
    for path in [&a, &b] {
        fs::write(path, EPISODE_ASS).expect("write fixture");
    }
    let (a, _root, _grid, editor, vcx) = mount_grid_and_editor(cx, &a, None);
    replace_in_line(&editor, 5..5, "!", vcx);
    assert!(step_in_line(&editor, TypingStep::Undo, vcx));

    let b = vcx.update(|_, cx| {
        let staged = load_ass_file_sync(&b, None).expect("stage b");
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let id = workspace.update(cx, |workspace, cx| {
            workspace.activate_staged(staged, cx).expect("open b")
        });
        let session = workspace.read(cx).session_entity(id).expect("b");
        session.update(cx, |session, cx| {
            let first = session.document().lines().next().expect("line 1").id;
            session.set_selection(Selection::single(first), cx);
        });
        id
    });
    vcx.run_until_parked();
    assert!(!step_in_line(&editor, TypingStep::Redo, vcx));
    assert_eq!(first_line_and_draft(b, vcx), ("first".to_owned(), None));
    assert_eq!(first_line_and_draft(a, vcx), ("first".to_owned(), None));
}

#[gpui::test]
fn editor_workflow_edit_commit_undo_redo_save_and_reopen(cx: &mut TestAppContext) {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/fixtures/approved-departures/inputs/unknown-sections.ass");
    let dir = TempDirGuard::new("editor-workflow");
    let copy = dir.path().join("copy.ass");
    fs::copy(&fixture, &copy).expect("copy unknown-sections.ass");
    let original = fs::read(&copy).expect("read original fixture");

    let (doc_id, _root, grid_panel, editor, vcx) = mount_grid_and_editor(cx, &copy, Some(b"0.1.0"));
    vcx.run_until_parked();

    let mut observed = Vec::new();

    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    vcx.update(|window, cx| {
        let input = editor.read(cx).original_input().clone();
        input.update(cx, |view, cx| {
            view.focus(window, cx);
            let end = view.content().encode_utf16().count();
            view.select_utf16(end, end, Some(window), cx);
            view.replace_text_in_range(None, " edited", window, cx);
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    vcx.simulate_keystrokes("ctrl-z");
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    vcx.simulate_keystrokes("ctrl-y");
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    let outcome = save_document_sync(vcx, doc_id, Some(b"SGVsbG8=".to_vec()));
    observed.push(if outcome.published() {
        "Saved".to_owned()
    } else {
        "Failed".to_owned()
    });

    assert_eq!(observed.len(), 6);
    assert_eq!(observed[0], "Gate");
    assert_eq!(observed[1], "Gate edited");
    assert_ne!(observed[2], "Gate edited");
    assert_eq!(observed[3], "Gate");
    assert_eq!(observed[4], "Gate edited");
    assert_eq!(observed[5], "Saved");

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = ws.active_session(cx).expect("active session");
        assert!(!session.is_dirty(), "document is clean after saving");
    });

    let mut expected = original;
    let gate_pos = find_subslice(&expected, b",,Gate\r\n").expect("Gate line in fixture");
    expected.splice(
        gate_pos..gate_pos + b",,Gate\r\n".len(),
        b",,Gate edited\r\n".iter().copied(),
    );
    let ycbcr = b"YCbCr Matrix: TV.601\r\n";
    let ycbcr_pos = find_subslice(&expected, ycbcr).expect("YCbCr Matrix in fixture");
    expected.splice(
        ycbcr_pos..ycbcr_pos + ycbcr.len(),
        b"YCbCr Matrix: TV.601\r\nActive Line: 0\r\n\r\n[Aegisub Project Garbage]\r\nActive Line: 0\r\n\r\n"
            .iter()
            .copied(),
    );

    let mut saved = fs::read(&copy).expect("read saved copy.ass");
    let header = b"[Script Info]\r\n";
    let gen_prefix = b"[Script Info]\r\n; Script generated by HikariSub v";
    let url = b"; https://hikarisub.org/\r\n";
    let pair = find_subslice(&saved, gen_prefix).expect("generator pair starts Script Info");
    let url_rel = find_subslice(&saved[pair..], url).expect("generator URL line");
    let pair_end = pair + url_rel + url.len();
    saved.drain(pair + header.len()..pair_end);

    assert!(
        saved.starts_with(&expected),
        "only the edited line changed on disk"
    );
    let tail = &saved[expected.len()..];
    assert_eq!(tail, b"\r\n[Hikari]\r\nLayout=SGVsbG8=\r\n");

    let reopened = load_ass_file_sync(&copy, None).expect("reopen saved file");
    let first_line = reopened
        .loaded
        .document
        .lines()
        .next()
        .expect("reopened first line");
    assert_eq!(first_line.text.as_slice(), b"Gate edited");
}

#[gpui::test]
fn line_fields_workflow_layer_actor_comment_save_and_reopen(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("line-fields-workflow");
    let path = dir.path().join("fields.ass");
    fs::write(
        &path,
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, \
         Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
         MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n\
         Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n",
    )
    .expect("write fields.ass");

    let (doc_id, _root, grid_panel, editor, vcx) = mount_grid_and_editor(cx, &path, None);
    vcx.run_until_parked();

    let mut observed = Vec::new();
    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| editor.read(cx).number_field(0).text.clone()));

    vcx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.type_into_number_field(0, "7", cx);
            e.commit_from_field(false, cx);
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));
    observed.push(vcx.update(|_, cx| editor.read(cx).number_field(0).text.clone()));

    vcx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            assert!(e.undo_in_editor(window, cx));
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));
    observed.push(vcx.update(|_, cx| editor.read(cx).number_field(0).text.clone()));

    vcx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            assert!(e.redo_in_editor(window, cx));
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| editor.read(cx).number_field(0).text.clone()));

    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.set_actor_edit_text("Narrator", cx);
            e.commit_from_field(false, cx);
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    }));

    vcx.update(|_, cx| {
        editor.update(cx, |e, cx| {
            e.toggle_comment(cx);
        });
    });
    vcx.run_until_parked();
    observed.push(vcx.update(|_, cx| editor.read(cx).state().comment().to_string()));
    observed.push(vcx.update(|_, cx| editor.read(cx).state().chars_text()));

    let outcome = save_document_sync(vcx, doc_id, None);
    observed.push(if outcome.published() {
        "Saved".to_owned()
    } else {
        "Failed".to_owned()
    });

    assert_eq!(observed.len(), 10);
    assert_eq!(observed[0], "0");
    assert_eq!(observed[1], "two");
    assert_eq!(observed[2], "0");
    assert_eq!(observed[3], "one");
    assert_eq!(observed[4], "0");
    assert_eq!(observed[5], "7");
    assert_eq!(observed[6], "three");
    assert_eq!(observed[7], "true");
    assert_eq!(observed[8], "");
    assert_eq!(observed[9], "Saved");

    let saved = fs::read(&path).expect("read saved fields.ass");
    assert!(
        find_subslice(
            &saved,
            b"Dialogue: 7,0:00:01.00,0:00:02.00,Default,,0,0,0,,one"
        )
        .is_some()
    );
    assert!(
        find_subslice(
            &saved,
            b"Dialogue: 0,0:00:03.00,0:00:04.00,Default,Narrator,0,0,0,,two"
        )
        .is_some()
    );
    assert!(
        find_subslice(
            &saved,
            b"Comment: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three"
        )
        .is_some()
    );

    let reopened = load_ass_file_sync(&path, None).expect("reopen fields.ass");
    let lines: Vec<_> = reopened.loaded.document.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].layer.value, 7);
    assert_eq!(lines[1].actor.as_slice(), b"Narrator");
    assert!(lines[2].comment);
}
