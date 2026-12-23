use gpui::App;

pub(crate) fn install(cx: &mut App) {
    cx.set_global(hikari_tools_ui::MediaHelperPath(crate::helper_path(
        "hikari-media-helper",
    )));
    hikari_tools_ui::register_minor_dialogs(cx);
}
