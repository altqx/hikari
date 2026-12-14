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

fn read_system_scheme(appearance: WindowAppearance, cx: &mut App) -> ThemeType {
    let scheme = theme_type(appearance, high_contrast_on());
    cx.set_global(SystemColorScheme(Some(scheme)));
    scheme
}

/// Publishes the system's light, dark or high-contrast look before the settings pick a theme.
pub fn install(cx: &mut App) {
    read_system_scheme(cx.window_appearance(), cx);
}

/// Re-picks the theme when the system look changes, as Qt does under `appearance.followSystem`.
pub fn follow(window: &Window) -> Subscription {
    window.observe_window_appearance(|window, cx| {
        let scheme = read_system_scheme(window.appearance(), cx);
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
            return;
        };
        let (id, resolved) =
            resolve_theme_from_settings(settings.read(cx), Some(scheme), WindowId(0));
        set_active_theme(id, resolved, cx);
    })
}
