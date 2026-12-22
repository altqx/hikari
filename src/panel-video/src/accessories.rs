use gpui::{AnyView, App, BorrowAppContext as _, Global};

type AccessoryFactory = Box<dyn Fn(&mut App) -> AnyView>;

/// Views the app plugs into every Video panel: the visual tool rail left of the stage and the
/// visual tool bar above the seek bar.
pub struct VideoPanelAccessories {
    pub rail: AccessoryFactory,
    pub tool_bar: AccessoryFactory,
}

impl Global for VideoPanelAccessories {}

pub fn install_video_panel_accessories(accessories: VideoPanelAccessories, cx: &mut App) {
    cx.set_global(accessories);
}

pub(crate) fn build_video_panel_accessories(cx: &mut App) -> (Option<AnyView>, Option<AnyView>) {
    if !cx.has_global::<VideoPanelAccessories>() {
        return (None, None);
    }
    cx.update_global::<VideoPanelAccessories, _>(|accessories, cx| {
        (
            Some((accessories.rail)(cx)),
            Some((accessories.tool_bar)(cx)),
        )
    })
}
