use gpui::App;
use hikari_settings::WindowId;
use hikari_settings_ui::{SystemColorScheme, resolve_theme_from_settings};
use hikari_shell::{SettingsHandle, set_active_theme};
use hikari_theme::ThemeType;

#[cfg(windows)]
pub use windows::{follow, install};

#[cfg(target_os = "linux")]
pub use linux::install;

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

#[cfg(windows)]
mod windows {
    use gpui::{App, Subscription, Window, WindowAppearance};
    use hikari_os_hooks::high_contrast::high_contrast_on;
    use hikari_theme::ThemeType;

    use super::publish;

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

    /// Publishes the system's light, dark or high-contrast look before the settings pick a theme.
    pub fn install(_user_session: bool, cx: &mut App) {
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
}

#[cfg(target_os = "linux")]
mod linux {
    use gpui::{App, AsyncApp};
    use hikari_os_hooks::portal_look::{PreferredLook, follow_preferred_look};
    use hikari_settings::{UserFolder, UserFolderEnv};
    use hikari_theme::{SystemColorScheme, ThemeType, read_cached_scheme, write_cached_scheme};

    use super::publish;

    fn theme_type(scheme: SystemColorScheme) -> Option<ThemeType> {
        match scheme {
            SystemColorScheme::Dark => Some(ThemeType::Dark),
            SystemColorScheme::Light => Some(ThemeType::Light),
            SystemColorScheme::Unknown => None,
        }
    }

    /// Publishes the look the desktop portal gave last time before the settings pick a theme, then
    /// follows the portal.
    pub fn install(user_session: bool, cx: &mut App) {
        if !user_session {
            return;
        }
        let cache_file = UserFolder::locate(&UserFolderEnv::current(false, None))
            .cache()
            .join("portal-scheme.txt");
        let mut shown = read_cached_scheme(&cache_file);
        publish(theme_type(shown), cx);
        cx.spawn(async move |cx: &mut AsyncApp| {
            follow_preferred_look(|look| {
                let scheme = match look {
                    Some(PreferredLook::Dark) => SystemColorScheme::Dark,
                    Some(PreferredLook::Light) => SystemColorScheme::Light,
                    None => SystemColorScheme::Unknown,
                };
                if scheme == shown {
                    return;
                }
                shown = scheme;
                write_cached_scheme(&cache_file, scheme);
                cx.update(|cx| publish(theme_type(scheme), cx));
            })
            .await
            .ok();
        })
        .detach();
    }
}
