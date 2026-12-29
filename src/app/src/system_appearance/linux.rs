use gpui::{App, AsyncApp};
use hikari_os_hooks::portal_look::{PreferredLook, follow_preferred_look};
use hikari_settings::{UserFolder, write_file_atomically};
use hikari_settings_ui::SystemColorScheme as SystemLook;
use hikari_theme::{SystemColorScheme, ThemeType, read_cached_scheme};

use super::{publish, shows_saved_theme};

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
    let cache_file = UserFolder::current().cache().join("portal-scheme.txt");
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
            let _ = match scheme {
                SystemColorScheme::Dark => write_file_atomically(&cache_file, b"dark\n", None),
                SystemColorScheme::Light => write_file_atomically(&cache_file, b"light\n", None),
                SystemColorScheme::Unknown => std::fs::remove_file(&cache_file),
            };
            cx.update(|cx| {
                if shows_saved_theme(cx) {
                    publish(theme_type(scheme), cx);
                } else {
                    cx.set_global(SystemLook(theme_type(scheme)));
                }
            });
        })
        .await
        .ok();
    })
    .detach();
}
