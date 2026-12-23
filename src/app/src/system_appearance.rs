use gpui::App;
use hikari_settings::WindowId;
use hikari_settings_ui::{SystemColorScheme, resolve_theme_from_settings};
use hikari_shell::{SettingsHandle, set_active_theme};
use hikari_theme::{HikariTheme, ThemeType};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::install;
#[cfg(windows)]
pub use windows::{follow, install};

/// Sets the system's look and re-picks the theme for it. `None` is an unknown look, which keeps the
/// chosen theme.
pub fn publish(scheme: Option<ThemeType>, cx: &mut App) {
    cx.set_global(SystemColorScheme(scheme));
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    let (id, resolved) = resolve_theme_from_settings(settings.read(cx), scheme, WindowId(0), cx);
    set_active_theme(id, resolved, cx);
}

/// Whether the theme on screen is the saved one, not one Getting started previews.
fn shows_saved_theme(cx: &App) -> bool {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return true;
    };
    let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
    let (saved, _) = resolve_theme_from_settings(settings.0.read(cx), scheme, WindowId(0), cx);
    HikariTheme::try_global(cx).is_none_or(|shown| shown.id == saved)
}
