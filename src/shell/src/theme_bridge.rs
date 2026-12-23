use gpui::{App, Rgba};
use hikari_settings::ids;
use hikari_theme::{
    BuiltinTheme, Colour, HikariTheme, ResolvedTheme, ThemePicks, ThemeType, apply_to_gpui,
    builtin_resolved, init,
};

#[inline]
pub fn colour_to_rgba(colour: Colour) -> Rgba {
    colour.to_gpui_rgba()
}

/// Returns the active [`ResolvedTheme`] from [`HikariTheme`], falling back to the built-in dark palette.
pub fn active_theme(cx: &App) -> ResolvedTheme {
    HikariTheme::try_global(cx)
        .map(|t| t.resolved)
        .unwrap_or_else(|| builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default()))
}

/// Initializes [`HikariTheme`] (and `gpui-component` / `IconBridge`) with the default dark theme if absent.
pub fn ensure_theme_initialized(cx: &mut App) {
    if !cx.has_global::<HikariTheme>() {
        init(BuiltinTheme::Dark, &ThemePicks::default(), cx);
    }
}

/// Applies a resolved theme to [`HikariTheme`] and refreshes all GPUI windows.
pub fn set_active_theme(id: impl Into<String>, resolved: ResolvedTheme, cx: &mut App) {
    apply_to_gpui(id, resolved, cx);
}

pub const fn theme_pair_setting(side: ThemeType) -> &'static str {
    match side {
        ThemeType::Light => ids::APPEARANCE_LIGHT_THEME,
        ThemeType::Dark => ids::APPEARANCE_DARK_THEME,
        ThemeType::HighContrastLight => ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
        ThemeType::HighContrastDark => ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME,
    }
}

pub const fn builtin_theme_title(theme: BuiltinTheme) -> &'static str {
    match theme {
        BuiltinTheme::Light => "options-light",
        BuiltinTheme::Dark => "options-dark",
        BuiltinTheme::HighContrastWhite => "options-high-contrast-white",
        BuiltinTheme::HighContrastBlack => "options-high-contrast-black",
    }
}
