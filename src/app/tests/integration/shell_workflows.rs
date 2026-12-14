#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use hikari_document::{DocumentId, Selection, load_ass_file_sync};
use hikari_editor::{EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_panel_grid::{
    GridPanelView, PasteColumnsState, copy_selected_lines, cut_selected_lines, paste_columns,
    paste_lines,
};
use hikari_panel_workspace::HistoryPanelView;
use hikari_seams::ServiceRegistry;
use hikari_settings::{Defaults, WindowId};
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, ProblemsEntity, ProblemsHandle,
    ServiceRegistryGlobal, SettingsEntity, SettingsHandle, SharedSessionEntity,
    SharedSessionHandle, SourceGeometry, StatusAlignment, StatusBarHandle, StatusBarHost,
    StatusBarInputs, WorkspaceEntity, WorkspaceHandle, active_theme, install_shell_globals,
    status_bar::source_aspect,
};

const HISTORY_ASS: &str = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Gate
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Door
";

const STATUS_ASS: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 480
Video File: ep1.mkv

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first
";

const THREE_ASS: &str = "\
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,b
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,c
";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-shell-workflows-{}-{}-{}",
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

struct ShellWorkflowHost {
    grid_panel: Entity<GridPanelView>,
    editor: Entity<EditorPanel>,
    history: Entity<HistoryPanelView>,
    status_bar: Entity<StatusBarHost>,
}

impl Render for ShellWorkflowHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.grid_panel.clone())
            .child(self.editor.clone())
            .child(self.history.clone())
            .child(self.status_bar.clone())
    }
}

fn install_workflow_globals(cx: &mut App) {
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
    cx.set_global(I18nHandle(i18n.clone()));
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
    let status_bar = cx.new(|_| StatusBarHost::new(i18n));
    cx.set_global(StatusBarHandle(status_bar));
}

struct MountedWorkflow<'a> {
    doc_id: DocumentId,
    _root: Entity<ShellWorkflowHost>,
    grid_panel: Entity<GridPanelView>,
    editor: Entity<EditorPanel>,
    history: Entity<HistoryPanelView>,
    status_bar: Entity<StatusBarHost>,
    vcx: &'a mut VisualTestContext,
}

fn mount_workflow_window<'a>(cx: &'a mut TestAppContext, path: &Path) -> MountedWorkflow<'a> {
    let mut doc_id = DocumentId(0);
    cx.update(|cx| {
        install_workflow_globals(cx);
        let staged = load_ass_file_sync(path, None).expect("stage fixture file");
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        doc_id = ws.update(cx, |w, cx| {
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
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let status_bar = cx.global::<StatusBarHandle>().0.clone();
        let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, cx));
        let editor = cx.new(|cx| EditorPanel::new(i18n.clone(), window, cx));
        let history = cx.new(|cx| HistoryPanelView::new(workspace, i18n, cx));
        ShellWorkflowHost {
            grid_panel,
            editor,
            history,
            status_bar,
        }
    });
    let (grid_panel, editor, history, status_bar) = vcx.update(|_, cx| {
        let host = root.read(cx);
        (
            host.grid_panel.clone(),
            host.editor.clone(),
            host.history.clone(),
            host.status_bar.clone(),
        )
    });
    MountedWorkflow {
        doc_id,
        _root: root,
        grid_panel,
        editor,
        history,
        status_bar,
        vcx,
    }
}

fn collect_line_texts(vcx: &mut VisualTestContext, doc_id: DocumentId) -> String {
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session(doc_id, cx).expect("session");
        let mut out = String::new();
        for line in session.document().lines() {
            out.push_str(&String::from_utf8_lossy(&line.text));
            out.push(';');
        }
        out
    })
}

fn collect_line_times(vcx: &mut VisualTestContext, doc_id: DocumentId) -> String {
    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session(doc_id, cx).expect("session");
        let mut out = String::new();
        for line in session.document().lines() {
            out.push_str(&format!(
                "{}-{};",
                line.start.value.microseconds() / 1000,
                line.end.value.microseconds() / 1000
            ));
        }
        out
    })
}

#[gpui::test]
fn history_workflow_steps_back_to_opened_document_text(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("history-workflow");
    let path = dir.path().join("history.ass");
    fs::write(&path, HISTORY_ASS).expect("write history.ass");

    let MountedWorkflow {
        doc_id,
        grid_panel,
        editor,
        history,
        vcx,
        ..
    } = mount_workflow_window(cx, &path);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();

    for suffix in [" one", " two"] {
        vcx.update(|window, cx| {
            let input = editor.read(cx).original_input().clone();
            input.update(cx, |view, cx| {
                view.focus(window, cx);
                let end = view.content().encode_utf16().count();
                view.select_utf16(end, end, Some(window), cx);
                view.replace_text_in_range(None, suffix, window, cx);
            });
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let session = ws.read(cx).session_entity(doc_id).expect("session");
            session.update(cx, |s, cx| {
                assert!(s.commit_draft(cx));
            });
        });
        vcx.run_until_parked();
    }

    let edited_text = vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    });
    assert_eq!(edited_text, "Gate one two");

    vcx.update(|_, cx| {
        let panel = history.read(cx);
        assert_eq!(panel.title(cx), "History");
        assert_eq!(panel.go_to_step_label(cx), "Go to step");
        assert_eq!(panel.steps().len(), 3);
        assert_eq!(panel.current_step(), 2);
        assert_eq!(panel.selected_step(), 2);
    });

    vcx.update(|window, cx| {
        let handle = history.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("up up");
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert_eq!(history.read(cx).selected_step(), 0);
        let moved = history.update(cx, |panel, cx| panel.go_to_selected_step(cx));
        assert!(moved);
    });
    vcx.run_until_parked();

    let restored_text = vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    });
    assert_eq!(restored_text, "Gate");
    assert_eq!(collect_line_texts(vcx, doc_id), "Gate;Door;");
}

#[gpui::test]
fn status_workflow_displays_video_fields_tooltip_and_mismatch_warning(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("status-workflow");
    let path = dir.path().join("ep1.ass");
    fs::write(&path, STATUS_ASS).expect("write ep1.ass");

    let MountedWorkflow {
        doc_id,
        status_bar,
        vcx,
        ..
    } = mount_workflow_window(cx, &path);
    vcx.run_until_parked();

    let (play_res_x, play_res_y, video_file) = vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let doc = ws.read(cx).session(doc_id, cx).expect("session").document();
        let px = doc
            .script_info(b"PlayResX")
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let py = doc
            .script_info(b"PlayResY")
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(0);
        let vf = doc
            .script_info(b"Video File")
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
        (px, py, vf)
    });
    assert_eq!((play_res_x, play_res_y), (640, 480));
    assert_eq!(video_file, "ep1.mkv");

    let before_input = StatusBarInputs {
        document: true,
        document_key: 1,
        ass: true,
        script_width: play_res_x,
        script_height: play_res_y,
        video: false,
        ..Default::default()
    };
    vcx.update(|_, cx| {
        status_bar.update(cx, |bar, cx| {
            bar.set_document_and_video_status(&before_input, "", cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let bar = status_bar.read(cx);
        let subs = bar
            .segment("subtitles_resolution")
            .expect("subtitles resolution segment");
        assert_eq!(subs.text.as_ref(), "Subtitles 640 \u{00D7} 480");
        assert!(!subs.warning);
        assert!(bar.segment("video_zoom").is_none());
        assert!(bar.segment("video_duration").is_none());
        assert!(bar.segment("frames_per_second").is_none());
        assert!(bar.segment("video_resolution").is_none());
        assert!(bar.segment("video_name").is_none());
        assert!(
            bar.segments()
                .iter()
                .filter(|s| s.alignment == StatusAlignment::Left)
                .all(|s| !s.text.contains("ep1"))
        );
    });

    let after_input = StatusBarInputs {
        document: true,
        document_key: 1,
        ass: true,
        script_width: play_res_x,
        script_height: play_res_y,
        video: true,
        client_width: 320,
        frame_width: 320,
        frame_height: 240,
        zoom_percent: 1.0,
        duration_ms: 1960,
        fps: 23.976,
        aspect: source_aspect(SourceGeometry {
            width: 320,
            height: 240,
            sar_num: 1,
            sar_den: 1,
        }),
        video_path: dir.path().join(&video_file).to_string_lossy().into_owned(),
    };
    vcx.update(|_, cx| {
        status_bar.update(cx, |bar, cx| {
            bar.set_document_and_video_status(&after_input, "", cx);
        });
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let bar = status_bar.read(cx);
        assert_eq!(
            bar.segment("video_zoom").unwrap().text.as_ref(),
            "Zoom 100 %"
        );
        assert_eq!(
            bar.segment("video_duration").unwrap().text.as_ref(),
            "Length 00:00:01,960"
        );
        let fps = bar.segment("frames_per_second").unwrap();
        assert_eq!(fps.text.as_ref(), "23.976 fps");
        assert!(!fps.warning);

        let vid_res = bar.segment("video_resolution").unwrap();
        assert_eq!(vid_res.text.as_ref(), "Video 320 \u{00D7} 240");
        assert!(!vid_res.warning);
        let tip = vid_res.tooltip.as_deref().expect("video tooltip");
        assert!(tip.starts_with("Video resolution, aspect ratio 4 : 3, shown at "));
        assert!(tip.ends_with('%'));

        let subs = bar.segment("subtitles_resolution").unwrap();
        assert_eq!(subs.text.as_ref(), "Subtitles 640 \u{00D7} 480");
        assert!(subs.warning);
        assert!(bar.resolution_mismatch());

        assert_eq!(bar.segment("video_name").unwrap().text.as_ref(), "ep1.mkv");
        assert!(
            bar.segments()
                .iter()
                .filter(|s| s.alignment == StatusAlignment::Left)
                .all(|s| !s.text.contains("ep1"))
        );

        let roles = active_theme(cx).roles;
        assert_ne!(roles.warning(), roles.muted());
        assert_ne!(roles.warning(), roles.text());
    });
}

#[gpui::test]
fn clipboard_workflow_copy_paste_cut_paste_columns_and_plain_text(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("clipboard-workflow");
    let path = dir.path().join("three.ass");
    fs::write(&path, THREE_ASS).expect("write three.ass");

    let MountedWorkflow {
        doc_id,
        grid_panel,
        editor,
        status_bar,
        vcx,
        ..
    } = mount_workflow_window(cx, &path);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let grid = grid_panel.read(cx).grid().clone();
        let handle = grid.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    });
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();

    let copied = vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        copy_selected_lines(&session, cx)
    });

    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        assert!(paste_lines(&session, &copied, Some(&status_bar), cx));
    });
    vcx.run_until_parked();

    assert_eq!(collect_line_texts(vcx, doc_id), "a;a;b;c;");
    vcx.update(|_, cx| {
        assert_eq!(
            status_bar.read(cx).selection_status_text(),
            "1 line selected"
        );
    });

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        assert!(cut_selected_lines(&session, Some(&status_bar), cx).is_some());
    });
    vcx.run_until_parked();
    assert_eq!(collect_line_texts(vcx, doc_id), "a;b;c;");

    vcx.simulate_keystrokes("end");
    vcx.run_until_parked();

    let mut chooser = PasteColumnsState::new();
    chooser.open(true);
    assert!(chooser.is_open());
    assert!(chooser.toggle_column(9));
    assert!(chooser.is_checked(9));
    let mask = chooser.mask();
    chooser.close();

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        assert!(paste_columns(
            &session,
            "Dialogue: 9,0:00:09.00,0:00:10.00,Other,,0,0,0,,pasted text",
            mask,
            Some(&status_bar),
            cx,
        ));
    });
    vcx.run_until_parked();

    assert_eq!(collect_line_texts(vcx, doc_id), "a;b;pasted text;");
    let editor_text = vcx.update(|_, cx| {
        editor
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    });
    assert_eq!(editor_text, "pasted text");

    vcx.update(|_, cx| {
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        let session = ws.read(cx).session_entity(doc_id).expect("session");
        assert!(paste_lines(
            &session,
            "plain one\nplain two\nplain three",
            Some(&status_bar),
            cx,
        ));
    });
    vcx.run_until_parked();

    assert_eq!(
        collect_line_texts(vcx, doc_id),
        "a;b;plain one;plain two;plain three;pasted text;"
    );
    assert_eq!(
        collect_line_times(vcx, doc_id),
        "1000-2000;1000-2000;0-0;0-0;0-0;1000-2000;"
    );
}

#[gpui::test]
fn grid_commands_edit_lines_and_undo_step_by_step(cx: &mut TestAppContext) {
    let dir = TempDirGuard::new("grid-commands");
    let path = dir.path().join("three.ass");
    fs::write(&path, THREE_ASS).expect("write three.ass");

    let MountedWorkflow { doc_id, vcx, .. } = mount_workflow_window(cx, &path);
    vcx.run_until_parked();
    let run = |vcx: &mut VisualTestContext, id: &str| {
        vcx.update(|window, cx| {
            hikari_shell::CommandRegistry::dispatch_global(
                id,
                &serde_json::Value::Null,
                Some(window),
                cx,
            )
            .unwrap_or_else(|err| panic!("{id}: {err:?}"));
        });
        vcx.run_until_parked();
    };
    let select = |vcx: &mut VisualTestContext, rows: &[usize]| {
        vcx.update(|_, cx| {
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let session = ws.read(cx).session_entity(doc_id).expect("session");
            let ids: Vec<_> = session.read(cx).document().lines().map(|l| l.id).collect();
            let mut selection = Selection::single(ids[rows[0]]);
            selection.selected.extend(rows.iter().map(|&r| ids[r]));
            session.update(cx, |s, cx| s.set_selection(selection, cx));
        });
    };

    select(vcx, &[0]);
    run(vcx, "GRID_DUPLICATE_LINES");
    assert_eq!(collect_line_texts(vcx, doc_id), "a;a;b;c;");
    run(vcx, "GRID_MOVE_DOWN");
    assert_eq!(collect_line_texts(vcx, doc_id), "a;b;a;c;");
    run(vcx, "GLOBAL_SORT_ALL_BY_TEXT");
    assert_eq!(collect_line_texts(vcx, doc_id), "a;a;b;c;");
    select(vcx, &[2, 3]);
    run(vcx, "GRID_JOIN_LINES");
    assert_eq!(collect_line_texts(vcx, doc_id), "a;a;b\\Nc;");
    run(vcx, "GRID_COPY");
    select(vcx, &[0]);
    run(vcx, "GRID_PASTE");
    assert_eq!(collect_line_texts(vcx, doc_id), "b\\Nc;a;a;b\\Nc;");

    for expected in ["a;a;b\\Nc;", "a;a;b;c;", "a;b;a;c;", "a;a;b;c;", "a;b;c;"] {
        vcx.update(|_, cx| {
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let session = ws.read(cx).session_entity(doc_id).expect("session");
            assert!(session.update(cx, |s, cx| s.undo(cx)));
        });
        assert_eq!(collect_line_texts(vcx, doc_id), expected);
    }
}
