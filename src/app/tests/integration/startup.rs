#![forbid(unsafe_code)]

use std::process::Command;

use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, Window, div,
};
use hikari_editor::{EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_panel_grid::GridPanelView;
use hikari_seams::ServiceRegistry;
use hikari_settings::{Defaults, WindowId};
use hikari_shell::{
    CommandRegistry, EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle,
    InlineOverlayHandle, InlineOverlayHost, Keymap, MediaSessionEntity, MediaSessionHandle,
    MenuBarHost, ProblemsEntity, ProblemsHandle, ServiceRegistryGlobal, SettingsEntity,
    SettingsHandle, SharedSessionEntity, SharedSessionHandle, StatusBarHost, WorkspaceEntity,
    WorkspaceHandle, default_menu_bar, install_shell_globals, install_status_bar, status_bar_in,
};
use hikari_theme::{BuiltinTheme, ThemePicks};

struct StartupShellView {
    menu_bar: Entity<MenuBarHost>,
    grid_panel: Entity<GridPanelView>,
    editor: Entity<EditorPanel>,
    status_bar: Entity<StatusBarHost>,
}

impl Render for StartupShellView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.menu_bar.clone())
            .child(self.grid_panel.clone())
            .child(self.editor.clone())
            .child(self.status_bar.clone())
    }
}

fn install_startup_globals(cx: &mut App) {
    install_shell_globals(cx);
    hikari_theme::init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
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
    install_status_bar(WindowId(0), status_bar, cx);
}

#[gpui::test]
fn hikari_app_startup(cx: &mut TestAppContext) {
    let output = Command::new(env!("CARGO_BIN_EXE_hikarisub"))
        .arg("--version")
        .output()
        .expect("run hikarisub --version");
    assert!(
        output.status.success(),
        "hikarisub --version failed (status {:?}):\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected package version in stdout, got: {stdout:?}"
    );

    let active_doc = cx.update(|cx| {
        install_startup_globals(cx);
        let ws = cx.global::<WorkspaceHandle>().0.clone();
        ws.update(cx, |w, cx| w.create_new(cx))
    });
    cx.run_until_parked();

    let (root, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        let status_bar = status_bar_in(WindowId(0), cx).unwrap();
        let menu_bar =
            cx.new(|_| MenuBarHost::new(default_menu_bar(), i18n.clone(), Keymap::with_defaults()));
        let grid_panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
        let editor = cx.new(|cx| EditorPanel::new(i18n, window, cx));
        StartupShellView {
            menu_bar,
            grid_panel,
            editor,
            status_bar,
        }
    });
    vcx.run_until_parked();

    vcx.update(|_, cx| {
        assert!(!cx.global::<CommandRegistry>().command_ids().is_empty());
        assert_eq!(
            cx.global::<WorkspaceHandle>().0.read(cx).active_document(),
            Some(active_doc)
        );
        let shell = root.read(cx);
        assert!(!shell.menu_bar.read(cx).model().menus.is_empty());
        assert_eq!(
            shell.status_bar.read(cx).selection_status_text(),
            "1 line selected"
        );
    });
}

#[test]
fn unknown_cli_flags_and_incomplete_git_drivers_exit_2() {
    let bin = env!("CARGO_BIN_EXE_hikarisub");

    for flag in ["--definitely-not-a-flag", "-z"] {
        let output = Command::new(bin).arg(flag).output().expect("run hikarisub");
        assert_eq!(output.status.code(), Some(2), "flag={flag}");
        assert!(output.stdout.is_empty(), "stdout for {flag}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("Unknown option: {flag}")),
            "unexpected stderr for {flag}: {stderr:?}"
        );
    }

    for driver in ["--git-diff-driver", "--git-merge-driver"] {
        let output = Command::new(bin)
            .arg(driver)
            .output()
            .expect("run hikarisub");
        assert_eq!(output.status.code(), Some(2), "driver={driver}");
        assert!(output.stdout.is_empty(), "stdout for {driver}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("usage:") && stderr.contains(driver),
            "unexpected stderr for {driver}: {stderr:?}"
        );
    }
}
