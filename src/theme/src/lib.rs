#![forbid(unsafe_code)]

pub mod assets;
pub mod colour;
pub mod controls;
pub mod gpui_adapter;
pub mod icons;
pub mod manager;
pub mod parse;
pub mod system_scheme;
pub mod tokens;

pub use assets::{HikariAssets, IconManifest, IconMetadata, bundled_icon_svg};
pub use colour::Colour;
pub use controls::{
    AccentSwatchEntry, ActionControlMetrics, ComboBoxAccessibility, ControlKind,
    ControlOutlineSpec, ControlRowMetrics, FocusRingSpec, FocusableControl, HighContrastPickMeta,
    IconButtonVisualState, JoinedPrimaryPair, LuaTrustBarContrastSpec, MAX_SOURCE_SCAN_BYTES,
    RunLineContrastSpec, build_accent_swatch_report, capped_label_truncated, contact_sheet_pages,
    contact_sheet_rows, detect_glyph_standin_buttons, high_contrast_picks,
    read_bounded_source_file, segmented_label_fits, settings_label_line_count,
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
    user_colours_from_setting_list, write,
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
