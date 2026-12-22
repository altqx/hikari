use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, Subscription, Window};
use hikari_launch::{
    ArtVariant, DARK_LOOK, LIGHT_LOOK, Look, ThemeType as LookType, art_for, format_startup_look,
    parse_look, starts_window, write_startup_look_if_changed,
};
use hikari_os_hooks::splash::{
    SplashColours, SplashScreen, apps_use_light_theme, dismiss_splash, show_splash,
};
use hikari_os_hooks::{RUNNING_MUTEX_NAME, named_setup_running, setup_running};
use hikari_settings::{UserFolder, UserFolderEnv};
use hikari_shell::active_theme;
use hikari_theme::{HikariTheme, ThemeType};

const LOOK_FILE: &str = "startup-look.txt";
const APP_ICON_RESOURCE: u16 = 1;

macro_rules! splash_art {
    ($variant:literal) => {
        [
            include_bytes!(concat!(
                "../../../assets/windows/splash/splash-",
                $variant,
                "-100.png"
            )),
            include_bytes!(concat!(
                "../../../assets/windows/splash/splash-",
                $variant,
                "-150.png"
            )),
            include_bytes!(concat!(
                "../../../assets/windows/splash/splash-",
                $variant,
                "-200.png"
            )),
            include_bytes!(concat!(
                "../../../assets/windows/splash/splash-",
                $variant,
                "-300.png"
            )),
        ]
    };
}

const DARK_ART: [&[u8]; 4] = splash_art!("dark");
const LIGHT_ART: [&[u8]; 4] = splash_art!("light");

/// Shows the native splash for a window-opening launch while no other copy or setup is running.
pub fn show(version: &str) {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if !starts_window(&arguments) || named_setup_running(RUNNING_MUTEX_NAME) || setup_running() {
        return;
    }
    let look = saved_look().unwrap_or(if apps_use_light_theme() {
        LIGHT_LOOK
    } else {
        DARK_LOOK
    });
    show_splash(SplashScreen {
        colours: SplashColours {
            background: look.background,
            text: look.text,
            muted: look.muted,
        },
        art: art_for(&look).map(|variant| match variant {
            ArtVariant::Dark => DARK_ART,
            ArtVariant::Light => LIGHT_ART,
        }),
        icon_resource: APP_ICON_RESOURCE,
        version: version.to_owned(),
    });
}

/// Called before the first frame draws: keeps the splash until that frame is on the screen.
pub fn dismiss_after_first_draw(window: &Window, cx: &mut App) {
    window.on_next_frame(|_, _| dismiss_splash());
    keep_startup_look(cx).detach();
}

fn saved_look() -> Option<Look> {
    let local = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    let bytes = fs::read(local.join("HikariSub").join("cache").join(LOOK_FILE)).ok()?;
    parse_look(std::str::from_utf8(&bytes[..bytes.len().min(128)]).ok()?)
}

/// Writes the active theme's look for the next start's splash, now and whenever the theme changes.
fn keep_startup_look(cx: &mut App) -> Subscription {
    let file = UserFolder::locate(&UserFolderEnv::current(false, None))
        .cache()
        .join(LOOK_FILE);
    write_look(&file, cx);
    cx.observe_global::<HikariTheme>(move |cx| write_look(&file, cx))
}

fn write_look(file: &Path, cx: &App) {
    let theme = active_theme(cx);
    let theme_type = match theme.theme_type {
        ThemeType::Light => LookType::Light,
        ThemeType::Dark => LookType::Dark,
        ThemeType::HighContrastLight => LookType::HighContrastLight,
        ThemeType::HighContrastDark => LookType::HighContrastDark,
    };
    let look = format_startup_look(
        theme.roles.background().0,
        theme.roles.text().0,
        theme.roles.muted().0,
        theme_type,
    );
    let _ = write_startup_look_if_changed(file, &look);
}
