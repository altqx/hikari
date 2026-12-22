use std::collections::BTreeSet;

use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px,
    size,
};
use hikari_ass::load_ass;
use hikari_document::{Command, DocumentId, Selection, SubtitleDocument};
use hikari_panel_video::{AspectChoice, VideoPanelView};
use hikari_seams::{Point2D, ServiceRegistry};
use hikari_settings::WindowId;
use hikari_shell::{
    DocumentSessionEntity, I18nEntity, I18nHandle, MediaSessionEntity, MediaSessionHandle,
    ServiceRegistryGlobal, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
    WorkspaceHandle, install_shell_globals,
};
use hikari_visual_overlay::{activate_family, register as register_visual};
use hikari_visual_tools::Family;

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

#[gpui::test]
fn tools_write_positions_in_the_documents_own_script_size(cx: &mut TestAppContext) {
    let (workspace, hd, sd) = cx.update(|cx| {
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
        let open = |document: SubtitleDocument, cx: &mut gpui::App| {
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
        };
        let sd = open(sign(640, 480), cx);
        let hd = open(sign(1920, 1080), cx);
        workspace.update(cx, |ws, cx| ws.set_active(hd, cx));
        register_visual(cx);
        (workspace, hd, sd)
    });
    let (panel, vcx) = cx.add_window_view(|_, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let mut panel = VideoPanelView::new(WindowId(0), i18n, cx);
        panel.set_dummy_video(1280, 720, cx);
        panel
    });
    vcx.simulate_resize(size(px(1000.0), px(700.0)));
    vcx.update(|_, cx| activate_family(Family::Position, cx));
    vcx.run_until_parked();

    let hd_session = session_of(vcx, hd);
    drag(
        vcx,
        &panel,
        Point2D::new(0.5, 0.5),
        Point2D::new(0.25, 0.25),
    );
    let (x, y) = pos_of(vcx, &hd_session);
    assert!(
        (x - 480.0).abs() < 4.0 && (y - 270.0).abs() < 4.0,
        "a quarter into 1920x1080, not ({x},{y})"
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
    let (x, y) = pos_of(vcx, &hd_session);
    assert!(
        (x - 960.0).abs() < 4.0 && (y - 540.0).abs() < 4.0,
        "the middle of the zoomed picture, not ({x},{y})"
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
