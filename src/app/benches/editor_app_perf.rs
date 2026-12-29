#![forbid(unsafe_code)]

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::hint::black_box;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Entity, EntityInputHandler as _, Focusable as _,
    TestAppContext, VisualTestContext,
};
use hikari_dock::{
    DockLayout, DockWorkspace, FloatingWindowConfig, SideBarFrameState, WorkspaceEnvelope,
};
use hikari_document::Selection;
use hikari_editor::{EDITOR_PANEL_NAME, EditorPanel, EditorPanelRegistration, bind_ass_input_keys};
use hikari_panel_grid::{GridPanelRegistration, PANEL_GRID};
use hikari_perf::bench::{
    BenchArgs, BenchSpec, BenchUnit, BenchmarkResult, run_with_setup, wants_workload, write_report,
};
use hikari_perf::host;
use hikari_seams::ServiceRegistry;
use hikari_settings::Defaults;
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, PanelCatalog,
    PanelRegistration as _, PanelRegistrationStore, ServiceRegistryGlobal, SettingsEntity,
    SettingsHandle, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity, WorkspaceHandle,
    install_shell_globals,
};

use common::{LINES_50K, mixed_script_50k};

const KEYSTROKES_PER_DISCARD: usize = 50;

fn install_app_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(GridPanelRegistration);
        panels.register(EditorPanelRegistration);
    });
    cx.set_global(ServiceRegistryGlobal::new(ServiceRegistry::new()));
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

fn bench_app_editor_keystroke_50k() -> BenchmarkResult {
    let mut cx = TestAppContext::single();
    cx.update(install_app_globals);

    let editor_cell: RefCell<Option<Entity<EditorPanel>>> = RefCell::new(None);
    let (_dock, vcx): (Entity<DockWorkspace>, &mut VisualTestContext) =
        cx.add_window_view(|window, cx| {
            let i18n = cx.global::<I18nHandle>().0.clone();
            let catalog = PanelCatalog::new();
            cx.update_global::<PanelRegistrationStore, _>(|store, cx| {
                store.bind_to_dock_registry(&i18n, cx);
            });
            let grid_entry = cx
                .global::<PanelRegistrationStore>()
                .get(PANEL_GRID)
                .cloned()
                .expect("grid registration")
                .build_entry(&i18n, window, cx);
            let editor_meta = EditorPanelRegistration
                .descriptor()
                .to_dock_meta(i18n.read(cx).runtime());
            let editor_entity = cx.new(|cx| EditorPanel::new(i18n.clone(), window, cx));
            let editor_entry = hikari_dock::DockPanelEntry::new(editor_meta, editor_entity.clone());
            *editor_cell.borrow_mut() = Some(editor_entity);
            catalog.insert(grid_entry);
            catalog.insert(editor_entry);

            let catalog_for_init = catalog.clone();
            let sidebars = SideBarFrameState::with_defaults(&[], &[], 1200.0);
            DockWorkspace::new(
                "hikari-bench-dock",
                catalog,
                move |dock_area, window, cx| {
                    let editor_view = catalog_for_init
                        .get(EDITOR_PANEL_NAME)
                        .expect("editor entry")
                        .panel_view();
                    let grid_view = catalog_for_init
                        .get(PANEL_GRID)
                        .expect("grid entry")
                        .panel_view();
                    dock_area.update(cx, |area, cx| {
                        area.set_center(
                            DockLayout::v_split()
                                .child(DockLayout::tabs().panel_view(editor_view, cx), None)
                                .child(DockLayout::tabs().panel_view(grid_view, cx), None),
                            window,
                            cx,
                        );
                    });
                    WorkspaceEnvelope::new("default", dock_area.read(cx).dump(cx))
                },
                sidebars,
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });

    let editor = editor_cell
        .into_inner()
        .expect("EditorPanel created during dock init");

    vcx.update(|_, cx| {
        let doc = mixed_script_50k("", "");
        let mid_id = doc.lines().nth(LINES_50K / 2).expect("middle line").id;
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let session = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("active session");
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(mid_id), cx);
        });
    });
    vcx.run_until_parked();
    let _ = vcx.refresh();

    let focus_end = |vcx: &mut VisualTestContext, editor: &Entity<EditorPanel>| {
        vcx.update(|window, cx| {
            let input = editor.read(cx).original_input().clone();
            let focus = input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            let len = input.read(cx).content().encode_utf16().count();
            input.update(cx, |i, cx| i.select_utf16(len, len, Some(window), cx));
        });
    };
    focus_end(vcx, &editor);
    let _ = vcx.refresh();

    let state = RefCell::new(0usize);
    let vcx_cell = RefCell::new(vcx);

    let spec = BenchSpec::standard("app.editor.keystroke.50k", BenchUnit::Ms);
    let mut result = run_with_setup(
        &spec,
        || {
            let typed = *state.borrow();
            if typed > 0 && typed.is_multiple_of(KEYSTROKES_PER_DISCARD) {
                let mut vcx = vcx_cell.borrow_mut();
                vcx.update(|_, cx| {
                    let workspace = cx.global::<WorkspaceHandle>().0.clone();
                    if let Some(session) = workspace.read(cx).active_session_entity() {
                        session.update(cx, |doc, cx| {
                            doc.update_session(cx, |s| s.discard_draft());
                        });
                    }
                });
                let _ = vcx.refresh();
                vcx.run_until_parked();
                focus_end(&mut vcx, &editor);
            }
            (b'a' + (typed % 26) as u8) as char
        },
        |ch| {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let mut vcx = vcx_cell.borrow_mut();
            let before_len = vcx.update(|window, cx| {
                let before_len = editor.read(cx).state().text().len();
                let input = editor.read(cx).original_input().clone();
                input.update(cx, |i, cx| {
                    i.replace_text_in_range(None, s, window, cx);
                });
                before_len
            });
            let _ = vcx.refresh();
            vcx.run_until_parked();
            let after_len = vcx.update(|_, cx| editor.read(cx).state().text().len());
            assert!(
                after_len > before_len,
                "app.editor.keystroke.50k: character did not reach the edit box"
            );
            *state.borrow_mut() += 1;
            black_box(after_len)
        },
    )
    .expect("app.editor.keystroke.50k bench succeeds");

    result.observations =
        BTreeMap::from([("keystrokesPerDiscard".into(), KEYSTROKES_PER_DISCARD as f64)]);
    println!(
        "{}: p50={:.3} ms  p95={:.3} ms  max={:.3} ms  spread={:.1}%",
        result.name, result.p50, result.p95, result.max, result.p95_spread_percent
    );
    result
}

fn main() {
    let args = BenchArgs::parse();

    let mut results = Vec::new();
    if wants_workload(args.only.as_deref(), "app.editor.keystroke.50k") {
        results.push(bench_app_editor_keystroke_50k());
    }

    if let Some(path) = args.out {
        let host = host::current();
        write_report(&path, &host, true, results).expect("write perf report");
    }
}
