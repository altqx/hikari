use gpui::{App, BorrowAppContext as _};
use hikari_shell::{
    I18nHandle, MenuItem, PanelRegistrationStore, register_panel_menu, register_panel_menu_handler,
};
use serde_json::{Value, json};

use crate::template_editor::PANEL_TEMPLATE_EDITOR;
use crate::template_state::TemplateEditor;
use crate::template_view::TemplateEditorRegistration;

const APPLY_SELECTED_ROW: &str = "templateApplySelected";
const MODE_ROW: &str = "templateMode";
const MODES: [(&str, bool); 2] = [("karaOK", true), ("Aegisub 3.2.2", false)];

/// Registers the Template editor panel and the rows at the top of its ⋯ menu. The rows are no
/// commands, because applying from here also trusts the templates' Lua.
pub(crate) fn register_template_panel(cx: &mut App) {
    if !cx.has_global::<PanelRegistrationStore>() {
        return;
    }
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(TemplateEditorRegistration);
    });
    register_panel_menu(cx, PANEL_TEMPLATE_EDITOR, |cx| menu_rows(cx));
    register_panel_menu_handler(cx, PANEL_TEMPLATE_EDITOR, |row, args, window, cx| {
        match TemplateEditor::try_of(window, cx) {
            Some(editor) => editor.update(cx, |editor, cx| match row {
                APPLY_SELECTED_ROW => {
                    editor.apply(true, cx);
                    true
                }
                MODE_ROW => {
                    let kara_ok = args.get("karaOK").and_then(Value::as_bool) == Some(true);
                    editor.edit(cx, |c, session| c.set_karaok_mode(kara_ok, session));
                    true
                }
                _ => false,
            }),
            None => false,
        }
    });
}

fn menu_rows(cx: &App) -> Vec<MenuItem> {
    let editor = TemplateEditor::active(cx);
    let state = editor.as_ref().and_then(|editor| {
        let editor = editor.read(cx);
        let session = editor.session(cx)?;
        let c = editor.controller();
        let can_apply = (!editor.makes_lines_live()).then(|| c.can_apply_selected(session));
        Some((can_apply, c.karaok_mode(session)))
    });
    let (can_apply, kara_ok) = match state {
        Some((can_apply, kara_ok)) => (can_apply, Some(kara_ok)),
        None => (Some(false), None),
    };
    let apply = cx
        .try_global::<I18nHandle>()
        .map(|i18n| {
            i18n.0
                .read(cx)
                .get("template-editor-apply-to-the-selected-lines")
                .into_owned()
        })
        .unwrap_or_default();
    let modes = MODES
        .iter()
        .map(|&(name, mode)| {
            MenuItem::literal(MODE_ROW, name)
                .args(json!({ "karaOK": mode }))
                .radio(kara_ok == Some(mode))
                .enabled(true)
                .into()
        })
        .collect();
    let apply = can_apply.map(|can_apply| {
        MenuItem::literal(APPLY_SELECTED_ROW, apply)
            .icon("select-lines")
            .enabled(can_apply)
            .into()
    });
    let modes = MenuItem::submenu(MODE_ROW, "template-editor-template-language", modes)
        .submenu_icon("template-editor");
    apply.into_iter().chain([modes]).collect()
}
