use gpui::App;

pub(crate) fn install(cx: &mut App) {
    hikari_tools_ui::register_minor_dialogs(cx);
}
