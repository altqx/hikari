use gpui::{App, Subscription, Window, WindowAppearance};
use hikari_os_hooks::high_contrast::high_contrast_on;
use hikari_settings::WindowId;
use hikari_settings_ui::{SystemColorScheme, resolve_theme_from_settings};
use hikari_shell::{SettingsHandle, set_active_theme};
use hikari_theme::ThemeType;

fn theme_type(appearance: WindowAppearance, high_contrast: bool) -> ThemeType {
    let light = matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    );
    match (high_contrast, light) {
        (false, true) => ThemeType::Light,
        (false, false) => ThemeType::Dark,
        (true, true) => ThemeType::HighContrastLight,
        (true, false) => ThemeType::HighContrastDark,
    }
}

/// Sets the system's look and re-picks the theme for it. `None` is an unknown look, which keeps the
/// chosen theme.
pub fn publish(scheme: Option<ThemeType>, cx: &mut App) {
    cx.set_global(SystemColorScheme(scheme));
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    let (id, resolved) = resolve_theme_from_settings(settings.read(cx), scheme, WindowId(0));
    set_active_theme(id, resolved, cx);
}

/// Publishes the system's light, dark or high-contrast look before the settings pick a theme.
pub fn install(cx: &mut App) {
    publish(
        Some(theme_type(cx.window_appearance(), high_contrast_on())),
        cx,
    );
}

/// Publishes the system look again when it changes.
pub fn follow(window: &Window) -> Subscription {
    window.observe_window_appearance(|window, cx| {
        publish(
            Some(theme_type(window.appearance(), high_contrast_on())),
            cx,
        );
    })
}
