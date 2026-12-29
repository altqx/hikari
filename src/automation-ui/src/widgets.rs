use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Pixels, SharedString, Subscription, Window,
    px,
};
use gpui_component::input::InputState;
use hikari_shell::controls::tinted_icon;
use hikari_shell::{I18nEntity, LocaleChanged, active_theme};
use hikari_theme::Colour;

pub(crate) fn filter_input<V: 'static>(
    hint_id: &'static str,
    i18n: &Entity<I18nEntity>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> (Entity<InputState>, Subscription) {
    let hint = move |i18n: &Entity<I18nEntity>, cx: &App| {
        SharedString::from(i18n.read(cx).get(hint_id).into_owned())
    };
    let shown = hint(i18n, cx);
    let filter = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(shown)
            .clean_on_escape()
    });
    let translated = filter.clone();
    let follow_language = cx.subscribe_in(
        i18n,
        window,
        move |_, i18n, _: &LocaleChanged, window, cx| {
            let hint = hint(i18n, cx);
            translated.update(cx, |filter, cx| filter.set_placeholder(hint, window, cx));
            cx.notify();
        },
    );
    (filter, follow_language)
}

pub(crate) fn body_px(window: &Window) -> f32 {
    f32::from(window.text_style().font_size.to_pixels(window.rem_size()))
}

pub(crate) fn small_px(window: &Window, less: f32) -> Pixels {
    px((body_px(window) - less).max(10.0))
}

pub(crate) fn icon(role: &str, size: f32, colour: Colour, window: &Window, cx: &App) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    tinted_icon(role, size, colour, accent, window, cx)
}
