#![forbid(unsafe_code)]

use gpui::{
    App, AppContext as _, Entity, Focusable as _, Keystroke, TestAppContext, VisualTestContext,
};
use hikari_a11y::{capture_tree_from_window, core::A11yTreeSnapshot};
use hikari_ass::load_ass;
use hikari_document::{Selection, SubtitleDocument};
use hikari_editor::{EditorPanel, bind_ass_input_keys, register_editor_panel};
use hikari_editor_core::EditorProblem;
use hikari_settings::Defaults;
use hikari_shell::{
    EditorFocusEntity, EditorFocusHandle, I18nEntity, I18nHandle, InlineOverlayHandle,
    InlineOverlayHost, MediaSessionEntity, MediaSessionHandle, SettingsEntity, SettingsHandle,
    SharedSessionEntity, SharedSessionHandle, WorkspaceEntity, WorkspaceHandle,
    install_shell_globals,
};

const A11Y_ASS: &str = "\
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,Ann,0,0,0,,first
";

const TLMODE_KEYS_ASS: &str = "\
[Script Info]
TLMode: Yes
TLMode Style: O

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,one two
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,jeden
Dialogue: 0,0:00:03.00,0:00:04.00,O,,0,0,0,,three
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,
";

fn install_editor_globals(cx: &mut App) {
    install_shell_globals(cx);
    bind_ass_input_keys(cx);
    register_editor_panel(cx);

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

fn open_script(vcx: &mut VisualTestContext, script: &str, row: usize) {
    vcx.update(|_window, cx| {
        let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        let line_id = doc.lines().nth(row).expect("sample row").id;
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let doc_id = workspace.update(cx, |ws, cx| ws.create_unsaved(doc, cx));
        let session = workspace
            .read(cx)
            .session_entity(doc_id)
            .expect("active session");
        session.update(cx, |s, cx| {
            s.set_selection(Selection::single(line_id), cx);
        });
    });
}

fn build_panel(cx: &mut TestAppContext) -> (Entity<EditorPanel>, &mut VisualTestContext) {
    cx.update(install_editor_globals);
    let (panel, vcx) = cx.add_window_view(|window, cx| {
        let i18n = cx.global::<I18nHandle>().0.clone();
        EditorPanel::new(i18n, window, cx)
    });
    (panel, vcx)
}

fn capture_tree(vcx: &mut VisualTestContext) -> A11yTreeSnapshot {
    vcx.simulate_accessibility_activation();
    let _ = vcx.refresh();
    vcx.run_until_parked();
    vcx.update(|window, _| capture_tree_from_window(window))
        .expect("accessibility must be active")
        .expect("valid GPUI accessibility JSON")
}

// parity: LineEditorA11y::metadataControlsAreNamed
#[gpui::test]
fn metadata_controls_are_named(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    open_script(vcx, A11Y_ASS, 0);
    vcx.run_until_parked();

    let has_line = vcx.update(|_, cx| panel.read(cx).state().has_line());
    assert!(has_line);

    let tree = capture_tree(vcx);
    let dump = tree.describe_tree();
    let expect = |role: &str, name: &str| {
        assert!(
            tree.has_node(role, name),
            "missing accessible node ({role}, {name:?})\n{dump}"
        );
    };

    expect("CheckBox", "Comment");
    expect("TextInput", "Layer");
    expect("TextInput", "Start");
    expect("TextInput", "End");
    expect("TextInput", "Duration");
    expect("ComboBox", "Style");
    expect("Button", "Edit style");
    expect("ComboBox", "Actor");
    expect("TextInput", "Left margin");
    expect("TextInput", "Right margin");
    expect("TextInput", "Vertical margin");
    expect("ComboBox", "Effect");
    expect("Button", "Text position");
    expect("Button", "Add a tag button…");
    assert!(
        !tree.has_node("RadioButton", "Show times"),
        "Show times radio should not be present\n{dump}"
    );
    assert!(
        !tree.has_node("RadioButton", "Show frames"),
        "Show frames radio should not be present\n{dump}"
    );
    expect("Label", "Wraps 5/43");
    expect("Label", "CPS 5/15");
}

// parity: ShellTest::editorShortcutsFollowTheLegacyDefaults
#[gpui::test]
fn editor_shortcuts_follow_the_legacy_defaults(cx: &mut TestAppContext) {
    let (panel, vcx) = build_panel(cx);
    vcx.update(|_, cx| {
        panel.update(cx, |p, cx| p.set_show_tags(false, cx));
    });
    open_script(vcx, TLMODE_KEYS_ASS, 0);
    vcx.run_until_parked();
    let _ = vcx.refresh();

    let orig_text = vcx.update(|_, cx| {
        panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    });
    assert_eq!(orig_text, "one two");

    vcx.update(|window, cx| {
        let input = panel.read(cx).original_input().clone();
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        input.update(cx, |i, cx| i.select_utf16(4, 4, Some(window), cx));
    });
    let _ = vcx.refresh();

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("shift-enter").unwrap(), cx);
    });
    vcx.run_until_parked();

    let (draft, displayed) = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .expect("active session");
        let draft = session
            .read(cx)
            .session()
            .draft_text()
            .map(|b| String::from_utf8_lossy(b).into_owned());
        let displayed = panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned();
        (draft, displayed)
    });
    assert_eq!(draft.as_deref(), Some("one\\Ntwo"));
    assert_eq!(displayed, "one\ntwo");

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-r").unwrap(), cx);
    });
    vcx.run_until_parked();
    let after_ctrl_r = vcx.update(|_, cx| {
        panel
            .read(cx)
            .original_input()
            .read(cx)
            .content()
            .to_owned()
    });
    assert_eq!(after_ctrl_r, "three");

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("alt-down").unwrap(), cx);
    });
    vcx.run_until_parked();
    let (line1_unconfirmed, line_count) = vcx.update(|_, cx| {
        let session = cx
            .global::<WorkspaceHandle>()
            .0
            .read(cx)
            .active_session_entity()
            .expect("active session");
        let s = session.read(cx);
        let lines: Vec<_> = s.session().document().lines().collect();
        (lines[1].unconfirmed, lines.len())
    });
    assert!(line1_unconfirmed);
    assert_eq!(line_count, 3);

    vcx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("ctrl-d").unwrap(), cx);
    });
    vcx.run_until_parked();
    let (after_ctrl_d, problem) = vcx.update(|_, cx| {
        let p = panel.read(cx);
        (
            p.original_input().read(cx).content().to_owned(),
            p.state().problem(),
        )
    });
    assert_eq!(after_ctrl_d, "three");
    assert_eq!(problem, EditorProblem::None);
}
