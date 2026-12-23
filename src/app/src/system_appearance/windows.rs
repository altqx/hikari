use gpui::{App, Subscription, Window, WindowAppearance};
use hikari_os_hooks::high_contrast::high_contrast_on;
use hikari_settings::{WindowId, ids};
use hikari_settings_ui::title_bar_look;
use hikari_shell::{SettingsChanged, SettingsHandle, active_theme};
use hikari_theme::{HikariTheme, ThemeType};

use super::{publish, shows_saved_theme};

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

/// Gives the title bars the theme's look. While the system is followed they keep the system's:
/// gpui reports neither its look nor its changes once an app chose one.
fn choose_title_bars(cx: &mut App) {
    let follows = follows_system(cx) && shows_saved_theme(cx);
    cx.set_window_appearance(title_bar_look(follows, active_theme(cx).theme_type));
}

/// Publishes the system's light, dark or high-contrast look before the settings pick a theme, and
/// again when following it is turned on.
pub fn install(_user_session: bool, cx: &mut App) {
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
