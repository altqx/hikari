use gpui::{App, Subscription, Window, WindowAppearance};
use hikari_os_hooks::high_contrast::high_contrast_on;
use hikari_settings::{WindowId, ids};
use hikari_settings_ui::{SystemColorScheme, resolve_theme_from_settings, title_bar_look};
use hikari_shell::{SettingsChanged, SettingsHandle, active_theme, set_active_theme};
use hikari_theme::{HikariTheme, ThemeType};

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

fn follows_system(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        settings
            .0
            .read(cx)
            .boolean(ids::APPEARANCE_FOLLOW_SYSTEM, WindowId(0))
    })
}

fn publish_system_look(cx: &mut App) {
    let look = theme_type(cx.window_appearance(), high_contrast_on());
    publish(Some(look), cx);
}

/// Whether the theme on screen is the saved one, not one Getting started previews.
fn shows_saved_theme(cx: &App) -> bool {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return true;
    };
    let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
    let (saved, _) = resolve_theme_from_settings(settings.0.read(cx), scheme, WindowId(0));
    HikariTheme::try_global(cx).is_none_or(|shown| shown.id == saved)
}

/// Gives the title bars the theme's look. While the system is followed they keep the system's:
/// gpui reports neither its look nor its changes once an app chose one.
fn choose_title_bars(cx: &mut App) {
    let follows = follows_system(cx) && shows_saved_theme(cx);
    cx.set_window_appearance(title_bar_look(follows, active_theme(cx).theme_type));
}

/// Publishes the system's light, dark or high-contrast look before the settings pick a theme, and
/// again when following it is turned on.
pub fn install(cx: &mut App) {
    publish_system_look(cx);
    choose_title_bars(cx);
    cx.observe_global::<HikariTheme>(choose_title_bars).detach();
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    cx.subscribe(&settings, |_, event: &SettingsChanged, cx| {
        let changed =
            event.full_reload || event.changed_ids.contains(&ids::APPEARANCE_FOLLOW_SYSTEM);
        if changed && follows_system(cx) {
            cx.set_window_appearance(None);
            publish_system_look(cx);
        }
    })
    .detach();
}

/// Publishes the system look again when it changes.
pub fn follow(window: &Window) -> Subscription {
    window.observe_window_appearance(|_, cx| {
        if follows_system(cx) && shows_saved_theme(cx) {
            publish_system_look(cx);
        }
    })
}
