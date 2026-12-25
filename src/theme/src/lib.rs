#![forbid(unsafe_code)]

pub mod assets;
pub mod colour;
pub mod colour_themes;
pub mod gpui_adapter;
pub mod icons;
pub mod manager;
pub mod parse;
pub mod system_scheme;
pub mod tokens;
pub mod ui_font;

pub use assets::{HikariAssets, IconManifest, IconMetadata, bundled_icon_svg};
pub use colour::Colour;
pub use colour_themes::{
    ColourTheme, PluginColourThemes, ThemeName, colour_themes, effective_colour_theme,
};
pub use gpui_adapter::{
    ActiveHikariTheme, HikariTheme, apply_to_gpui, init, to_gpui_component_colors,
    to_gpui_component_mode, to_semantic_tokens,
};
pub use icons::{
    IconBridge, IconColours, PluginIconTheme, device_icon_size, device_pixel_size, plugin_icon_role,
};
pub use manager::{
    ACCENTS_SETTING, COLOURS_SETTING, DEFAULT_ACCENT, FOLLOW_SYSTEM_SETTING, PAIR_SETTINGS,
    PluginTheme, PortalFactory, THEME_SETTING, ThemeChoice, ThemeListEntry, ThemeManager,
    ThemePalette, ThemeSettingValue, ThemeState, accent_choice_for, choice_from,
    effective_theme_id, fallback_builtin,
};
pub use parse::{
    accent_from_setting_list, builtin_file, builtin_json, builtin_resolved, check_contrast,
    complete, default_accent, load, parse, picks_from_settings, resolve,
    user_colours_from_setting_list, with_setting_entry, without_user_colours, write,
};
pub use system_scheme::{
    PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY, PortalColourScheme, PortalReadError,
    PortalReadyCallback, PortalSignalCallback, PortalTransport, PortalValue, SchemeChangeCallback,
    SystemColorScheme, read_cached_scheme, write_cached_scheme,
};
pub use tokens::{
    AccentChoice, AudioColours, BuiltinTheme, ContentColours, GRID_LABEL_NAMES, GridColours,
    GridLabel, PORT_KIND_COUNT, PORT_KIND_NAMES, PortKind, ROLE_COUNT, ROLE_NAMES, ResolvedTheme,
    Roles, SYNTAX_ROLE_COUNT, SYNTAX_ROLE_NAMES, SyntaxRole, ThemeFile, ThemeMetrics, ThemePicks,
    ThemeProblem, ThemeRole, ThemeType, VisualToolColours,
};
pub use ui_font::{
    DEFAULT_MONO_FONT_FAMILY, DEFAULT_UI_FONT_FALLBACKS, DEFAULT_UI_FONT_FAMILY,
    DEFAULT_UI_FONT_POINTS, RoleScale, TypeRole, UiFont, UiFontResolver, UiFontRoot, UiFontStyled,
    open_hikari_window, points_to_px,
};
