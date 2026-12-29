use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Entity, Modifiers, MouseButton, TestAppContext,
    VisualTestContext, Window, WindowBounds, WindowOptions, point, px, size,
};
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentId, Selection, SubtitleDocument};
use hikari_editor::{EditorPanel, register_editor_commands};
use hikari_panel_video::{
    AspectChoice, VideoPanelView, install_video_fullscreen_opener, register_video_panel,
    video_fullscreen_root,
};
use hikari_seams::{Point2D, ServiceRegistry};
use hikari_settings::{Defaults, WindowId};
use hikari_shell::{
    CommandRegistry, DocumentSessionEntity, EditorFocusEntity, EditorFocusHandle, I18nEntity,
    I18nHandle, InlineOverlayHandle, InlineOverlayHost, LineSpan, LineText, MediaSessionEntity,
    MediaSessionHandle, ServiceRegistryGlobal, SettingsEntity, SettingsHandle, SharedSessionEntity,
    SharedSessionHandle, WorkspaceEntity, WorkspaceHandle, install_shell_globals,
    key_dispatch_context, note_window_panel, register_shell_window, select_in_line,
};
use hikari_visual_overlay::{activate_family, register as register_visual, visual_tools};
use hikari_visual_tools::{Family, ValueEdit};
use serde_json::Value;

fn sign(width: i32, height: i32) -> SubtitleDocument {
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,5,10,10,10,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:20.00,Default,,0,0,0,,{{\\pos({},{})}}Sign\n",
        width / 2,
        height / 2
    );
    SubtitleDocument::new(load_ass(script.as_bytes()).document)
}

fn session_of(vcx: &VisualTestContext, id: DocumentId) -> Entity<DocumentSessionEntity> {
    vcx.read(|cx| {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        workspace.session_entity(id).expect("open document")
    })
}

fn pos_of(vcx: &VisualTestContext, session: &Entity<DocumentSessionEntity>) -> (f64, f64) {
    let text = session.read_with(vcx, |s, _| {
        let line = s.document().lines().next().expect("sign").text.clone();
        String::from_utf8(line).expect("text")
    });
    let (x, y) = text
        .strip_prefix("{\\pos(")
        .and_then(|rest| rest.split_once(")}"))
        .and_then(|(pos, _)| pos.split_once(','))
        .expect("a position at the start");
    (x.parse().expect("x"), y.parse().expect("y"))
}

fn picture_point(
    vcx: &VisualTestContext,
    panel: &Entity<VideoPanelView>,
    at: Point2D,
) -> gpui::Point<gpui::Pixels> {
    let picture = panel.read_with(vcx, |p, _| p.viewport().image_rect);
    point(
        px((picture.x + picture.width * at.x) as f32),
        px((picture.y + picture.height * at.y) as f32),
    )
}

fn drag(vcx: &mut VisualTestContext, panel: &Entity<VideoPanelView>, from: Point2D, to: Point2D) {
    let from = picture_point(vcx, panel, from);
    let to = picture_point(vcx, panel, to);
    vcx.simulate_mouse_move(from, None, Modifiers::none());
    vcx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

fn install_app(cx: &mut App) -> Entity<WorkspaceEntity> {
    install_shell_globals(cx);
    cx.set_global(ServiceRegistryGlobal::new(ServiceRegistry::new()));
    let i18n = cx.new(|_| I18nEntity::bundled());
    cx.set_global(I18nHandle(i18n));
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let shared = cx.new(|cx| {
        let mut shared = SharedSessionEntity::new();
        shared.bind_workspace(&workspace, cx);
        shared
    });
    cx.set_global(SharedSessionHandle(shared));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    register_visual(cx);
    workspace
}

fn open_sign(document: SubtitleDocument, cx: &mut App) -> DocumentId {
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    let line = document.lines().next().expect("sign").id;
    let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
    let session = workspace.read(cx).session_entity(id).expect("session");
    let selection = Selection {
        active: Some(line),
        selected: BTreeSet::from([line]),
        anchor: Some(line),
        extent: None,
    };
    session.update(cx, |s, cx| s.set_selection(selection, cx));
    id
}

fn open_video_window(cx: &mut TestAppContext) -> (Entity<VideoPanelView>, VisualTestContext) {
    let window = cx.add_window(|window, cx| {
        let shell = register_shell_window(window, cx);
        let i18n = cx.global::<I18nHandle>().0.clone();
        note_window_panel(&cx.entity(), window, cx);
        let mut panel = VideoPanelView::new(shell, i18n, cx);
        panel.set_dummy_video(1280, 720, cx);
        panel
    });
    let panel = window.root(cx).expect("open window");
    let vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.simulate_resize(size(px(1000.0), px(700.0)));
    (panel, vcx)
}

fn near(at: (f64, f64), x: f64, y: f64) -> bool {
    (at.0 - x).abs() < 4.0 && (at.1 - y).abs() < 4.0
}

#[gpui::test]
fn each_windows_tools_act_on_its_own_document(cx: &mut TestAppContext) {
    let workspace = cx.update(install_app);
    let (first_panel, mut first) = open_video_window(cx);
    let hd = cx.update(|cx| open_sign(sign(1920, 1080), cx));
    let (second_panel, mut second) = open_video_window(cx);
    let sd = cx.update(|cx| {
        workspace.update(cx, |ws, cx| ws.activate_window(WindowId(1), cx));
        open_sign(sign(640, 480), cx)
    });
    let (hd, sd) = (session_of(&first, hd), session_of(&first, sd));
    second.update(|window, cx| {
        CommandRegistry::dispatch_global("VIDEO_TOOL_POSITION", &Value::Null, Some(window), cx)
            .expect("position tool");
    });
    cx.run_until_parked();

    let (centre, quarter) = (Point2D::new(0.5, 0.5), Point2D::new(0.25, 0.25));
    drag(&mut first, &first_panel, centre, quarter);
    assert_eq!(pos_of(&first, &hd), (960.0, 540.0), "the pointer tool here");
    assert_eq!(pos_of(&first, &sd), (320.0, 240.0));

    cx.update(|cx| activate_family(WindowId(0), Family::Position, cx));
    cx.run_until_parked();
    drag(&mut first, &first_panel, centre, quarter);
    assert!(near(pos_of(&first, &hd), 480.0, 270.0));
    assert_eq!(pos_of(&first, &sd), (320.0, 240.0));

    drag(&mut second, &second_panel, centre, quarter);
    assert!(near(pos_of(&first, &hd), 480.0, 270.0));
    assert!(near(pos_of(&first, &sd), 160.0, 120.0));
}

#[gpui::test]
fn tools_write_positions_in_the_documents_own_script_size(cx: &mut TestAppContext) {
    let (workspace, hd, sd) = cx.update(|cx| {
        let workspace = install_app(cx);
        let sd = open_sign(sign(640, 480), cx);
        let hd = open_sign(sign(1920, 1080), cx);
        (workspace, hd, sd)
    });
    let (panel, mut window) = open_video_window(cx);
    let vcx = &mut window;
    vcx.update(|_, cx| activate_family(WindowId(0), Family::Position, cx));
    vcx.run_until_parked();

    let hd_session = session_of(vcx, hd);
    drag(
        vcx,
        &panel,
        Point2D::new(0.5, 0.5),
        Point2D::new(0.25, 0.25),
    );
    let at = pos_of(vcx, &hd_session);
    assert!(
        near(at, 480.0, 270.0),
        "a quarter into 1920x1080, not {at:?}"
    );

    panel.update(vcx, |p, cx| {
        p.set_zoom(1.5, cx);
        p.set_aspect_choice(AspectChoice::Standard4x3, cx);
    });
    vcx.run_until_parked();
    drag(
        vcx,
        &panel,
        Point2D::new(0.25, 0.25),
        Point2D::new(0.5, 0.5),
    );
    let at = pos_of(vcx, &hd_session);
    assert!(
        near(at, 960.0, 540.0),
        "the middle of the zoomed picture, not {at:?}"
    );

    let script_size = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        panel.read_with(vcx, |p, _| {
            let shown = p.viewport();
            (shown.script_width, shown.script_height)
        })
    };
    hd_session.update(vcx, |s, cx| {
        let revision = s.session().revision();
        s.run(
            Command::new(
                b"Script properties",
                revision,
                BTreeSet::new(),
                false,
                |d: &mut SubtitleDocument| {
                    d.set_script_info(b"PlayResX", b"1280".to_vec())
                        && d.set_script_info(b"PlayResY", b"720".to_vec())
                },
            ),
            cx,
        )
        .expect("edit");
    });
    assert_eq!(script_size(vcx), (1280.0, 720.0));
    hd_session.update(vcx, |s, cx| s.undo(cx));
    assert_eq!(script_size(vcx), (1920.0, 1080.0));
    workspace.update(vcx, |ws, cx| ws.set_active(sd, cx));
    assert_eq!(script_size(vcx), (640.0, 480.0));
}

#[gpui::test]
fn all_tags_writes_at_the_line_editors_caret(cx: &mut TestAppContext) {
    let document = cx.update(|cx| {
        install_app(cx);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.set_global(SettingsHandle(settings));
        let focus = cx.new(|_| EditorFocusEntity::new());
        cx.set_global(EditorFocusHandle(focus));
        let overlay = cx.new(|_| InlineOverlayHost::new());
        cx.set_global(InlineOverlayHandle(overlay));
        open_sign(sign(1920, 1080), cx)
    });
    let (_panel, mut window) = open_video_window(cx);
    let vcx = &mut window;
    let _editor = vcx.update(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let editor = cx.new(|cx| EditorPanel::new(i18n, window, cx));
        register_editor_commands(editor.clone(), cx);
        editor
    });
    vcx.run_until_parked();

    let after_two_letters = "{\\pos(960,540)}Si".len();
    vcx.update(|_, cx| {
        let caret = LineSpan::Raw(after_two_letters..after_two_letters);
        select_in_line(WindowId(0), LineText::OnVideo, caret, cx);
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| activate_family(WindowId(0), Family::Hydra, cx));
    let session = session_of(vcx, document);
    for value in ["3", "5"] {
        vcx.update(|_, cx| {
            let tools = visual_tools(WindowId(0), cx);
            tools.update(cx, |tools, cx| {
                assert!(tools.set_value("value0", value, ValueEdit::Commit, cx));
            });
        });
        vcx.run_until_parked();
        let text = session.read_with(vcx, |s, _| {
            let line = s.document().lines().next().expect("sign").text.clone();
            String::from_utf8(line).expect("text")
        });
        assert_eq!(text, format!("{{\\pos(960,540)}}Si{{\\blur{value}}}gn"));
    }
}

#[gpui::test]
fn letters_typed_in_a_full_screen_field_stay_out_of_the_video_shortcuts(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        install_app(cx);
        register_video_panel(cx);
        install_video_fullscreen_opener(
            Rc::new(|_, panel, _, cx| {
                let screen = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Fullscreen(screen)),
                    ..Default::default()
                };
                cx.open_window(options, |window, cx| {
                    video_fullscreen_root(panel, window, cx)
                })
                .detach();
            }),
            cx,
        );
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        cx.set_global(SettingsHandle(settings));
        open_sign(sign(1920, 1080), cx);
    });
    let (panel, mut docked) = open_video_window(cx);
    docked.update(|_, cx| activate_family(WindowId(0), Family::Hydra, cx));
    panel.update(&mut docked, |panel, cx| {
        assert!(panel.toggle_typesetting_fullscreen(None, cx));
    });
    docked.run_until_parked();
    let tools = docked.update(|_, cx| visual_tools(WindowId(0), cx));
    tools.update(&mut docked, |tools, cx| {
        assert!(tools.set_option("edit", 1, cx));
    });
    let window = panel.read_with(&docked, |panel, _| panel.fullscreen_window());
    let vcx = &mut VisualTestContext::from_window(window.expect("full screen"), cx);
    vcx.run_until_parked();

    vcx.update(|window, cx| {
        let typing = |window: &Window, cx: &App| {
            key_dispatch_context(&window.context_stack(), cx).in_text_field
        };
        for _ in 0..40 {
            if typing(window, cx) {
                break;
            }
            window.focus_next(cx);
        }
        assert!(typing(window, cx), "no text field in the All tags column");
    });
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("fs .");
    vcx.simulate_keystrokes("ctrl-a ctrl-c");
    let typed = vcx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(typed.as_deref(), Some("fs ."));
    assert!(panel.read_with(vcx, |panel, _| panel.is_typesetting_fullscreen()));
    let family = tools.read_with(vcx, |tools, _| tools.active_family());
    assert_eq!(family, Family::Hydra);

    let field = vcx.update(|window, cx| window.focused(cx));
    vcx.simulate_keystrokes("tab");
    assert_ne!(vcx.update(|window, cx| window.focused(cx)), field);
    vcx.simulate_keystrokes("shift-tab");
    assert_eq!(vcx.update(|window, cx| window.focused(cx)), field);
}
