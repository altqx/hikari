use std::borrow::Cow;

use gpui::{App, Global};

const BUNDLED_UI_FONTS: [&[u8]; 12] = [
    include_bytes!("../../../assets/fonts/noto/NotoSans-Regular.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSans-Medium.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSans-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSans-Bold.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSans-Italic.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSans-BoldItalic.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansMono-Bold.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Regular.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Medium.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/noto/NotoSansThaiLooped-Bold.ttf"),
];

struct BundledUiFontsAdded;

impl Global for BundledUiFontsAdded {}

pub(crate) fn register_bundled_ui_fonts(cx: &mut App) {
    if !cx.has_global::<BundledUiFontsAdded>() {
        add_bundled_ui_fonts(cx);
        cx.set_global(BundledUiFontsAdded);
    }
    cx.text_system()
        .set_default_fallbacks(Some(hikari_theme::UiFont::default_fallbacks()));
}

fn add_bundled_ui_fonts(cx: &App) {
    let fonts = BUNDLED_UI_FONTS.map(Cow::Borrowed);
    if cx.text_system().add_fonts(fonts.to_vec()).is_err() {
        for font in fonts {
            let _ = cx.text_system().add_fonts(vec![font]);
        }
    }
}
